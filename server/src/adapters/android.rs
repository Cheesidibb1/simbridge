// Android Emulator adapter using ADB

use super::interface::{AdapterError, AdapterSimulatorStatus, ScreenStream, SimulatorAdapter};
use async_trait::async_trait;
use simbridge_shared::protocol::{
    DeviceButton, GestureData, GesturePayload, GpsLocation, Notification, StreamQuality,
    SwipeDirection, TouchEventPayload, TransferDirection,
};
use std::path::Path;
use std::process::Command;

/// Android screen stream handle using ADB commands
pub struct AndroidScreenStream {
    device_id: String,
    stream_id: String,
    width: u32,
    height: u32,
    is_recording: bool,
    recording_pid: Option<u32>,
}

impl AndroidScreenStream {
    pub fn new(stream_id: String, device_id: String, width: u32, height: u32) -> Self {
        Self {
            stream_id,
            device_id,
            width,
            height,
            is_recording: false,
            recording_pid: None,
        }
    }

    /// Capture a single screenshot frame using adb screencap
    pub fn capture_frame(&self) -> Result<Vec<u8>, AdapterError> {
        let screenshot_path = std::env::temp_dir().join("simbridge-android-screen.png");
        let screenshot_path_string = screenshot_path.to_string_lossy().into_owned();

        // Use ADB to copy screenshot from device to server
        let output = Command::new("adb")
            .args([
                "-s",
                &self.device_id,
                "shell",
                "screencap",
                "/sdcard/screen.png",
            ])
            .output()
            .map_err(|e| AdapterError::CommandFailed(format!("ADB screencap failed: {}", e)))?;

        if !output.status.success() {
            return Err(AdapterError::CommandFailed(
                "Screenshot capture command failed on device".to_string(),
            ));
        }

        // Pull the screenshot file to local system
        std::process::Command::new("adb")
            .args([
                "-s",
                &self.device_id,
                "pull",
                "/sdcard/screen.png",
                &screenshot_path_string,
            ])
            .output()
            .map_err(|e| AdapterError::CommandFailed(format!("ADB pull failed: {}", e)))?;

        // Read the screenshot file
        let frame = std::fs::read(&screenshot_path).map_err(|e| {
            AdapterError::FileNotFound(screenshot_path.to_string_lossy().into_owned())
        })?;
        let _ = std::fs::remove_file(screenshot_path);
        Ok(frame)
    }

    /// Start recording screen to video file
    pub fn start_recording(&mut self) -> Result<(), AdapterError> {
        if self.is_recording {
            return Err(AdapterError::NotSupported);
        }

        let output = Command::new("adb")
            .args([
                "-s",
                &self.device_id,
                "shell",
                "screenrecord",
                "/sdcard/android_recording.mp4",
            ])
            .output()
            .map_err(|e| AdapterError::CommandFailed(format!("screenrecord failed: {}", e)))?;

        if !output.status.success() {
            return Err(AdapterError::CommandFailed(format!(
                "Screen recording failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }

        self.is_recording = true;
        Ok(())
    }

    /// Stop recording and return video path
    pub fn stop_recording(&mut self) -> Option<String> {
        if !self.is_recording {
            return None;
        }

        // Kill the screenrecord process
        if let Some(pid) = self.recording_pid.take() {
            let _ = Command::new("adb")
                .args(["-s", &self.device_id, "shell", "kill", &pid.to_string()])
                .output();
        }

        self.is_recording = false;
        Some("/sdcard/android_recording.mp4".to_string())
    }
}

/// Android Emulator adapter
#[derive(Clone)]
pub struct AndroidEmulatorAdapter {
    device_id: String,
    device_name: String,
    connected: bool,
    adb_path: String,
}

/// Resolve ADB without requiring the Android SDK to be on the server PATH.
pub fn resolve_adb_path() -> String {
    if let Ok(path) = std::env::var("SIMBRIDGE_ADB_PATH") {
        if !path.trim().is_empty() {
            return path;
        }
    }

    for variable in ["ANDROID_HOME", "ANDROID_SDK_ROOT"] {
        if let Ok(sdk_root) = std::env::var(variable) {
            let candidate = Path::new(&sdk_root)
                .join("platform-tools")
                .join(adb_executable());
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }

    #[cfg(windows)]
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidate = Path::new(&local_app_data)
            .join("Android")
            .join("Sdk")
            .join("platform-tools")
            .join(adb_executable());
        if candidate.is_file() {
            return candidate.to_string_lossy().into_owned();
        }
    }

    "adb".to_string()
}

/// Quote a string for the device's POSIX shell.
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Where an uploaded file lands on the device, chosen by extension.
fn device_dir_for(file_name: &str) -> &'static str {
    let ext = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "bmp" => "/sdcard/Pictures",
        "mp4" | "mov" | "mkv" | "webm" | "3gp" => "/sdcard/Movies",
        "mp3" | "m4a" | "wav" | "ogg" | "flac" | "aac" => "/sdcard/Music",
        _ => "/sdcard/Download",
    }
}

fn uuid_like_suffix() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod transfer_tests {
    use super::*;

    #[test]
    fn quotes_single_quotes() {
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote("$(rm -rf /)"), "'$(rm -rf /)'");
    }

    #[test]
    fn picks_dir_by_extension() {
        assert_eq!(device_dir_for("a.PNG"), "/sdcard/Pictures");
        assert_eq!(device_dir_for("a.pdf"), "/sdcard/Download");
        assert_eq!(device_dir_for("noext"), "/sdcard/Download");
    }
}

fn adb_executable() -> &'static str {
    if cfg!(windows) {
        "adb.exe"
    } else {
        "adb"
    }
}

impl AndroidEmulatorAdapter {
    pub fn new(device_id: String, device_name: String) -> Self {
        Self {
            device_id,
            device_name,
            connected: false,
            adb_path: resolve_adb_path(),
        }
    }

    pub fn with_adb_path(mut self, adb_path: String) -> Self {
        self.adb_path = adb_path;
        self
    }

    fn run_adb_command(&self, args: &[&str]) -> Result<String, AdapterError> {
        let output = Command::new(&self.adb_path)
            .args(["-s", &self.device_id])
            .args(args)
            .output()
            .map_err(|e| AdapterError::CommandFailed(format!("ADB command failed: {}", e)))?;

        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            Err(AdapterError::CommandFailed(format!(
                "ADB command failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )))
        }
    }

    fn run_adb_shell_command(&self, command: &str) -> Result<String, AdapterError> {
        self.run_adb_command(&["shell", command])
    }

    fn screen_size(&self) -> Result<(i32, i32), AdapterError> {
        let output = self.run_adb_command(&["shell", "wm", "size"])?;
        let size = output
            .lines()
            .rev()
            .find_map(|line| line.rsplit_once(':').map(|(_, value)| value.trim()))
            .unwrap_or(output.trim());
        let (width, height) = size.split_once('x').ok_or_else(|| {
            AdapterError::InvalidParameter("Could not determine screen size".into())
        })?;
        let width = width
            .parse::<i32>()
            .map_err(|_| AdapterError::InvalidParameter("Invalid screen width".into()))?;
        let height = height
            .parse::<i32>()
            .map_err(|_| AdapterError::InvalidParameter("Invalid screen height".into()))?;
        Ok((width, height))
    }
}

#[async_trait]
impl SimulatorAdapter for AndroidEmulatorAdapter {
    fn name(&self) -> &str {
        "android-emulator"
    }

    fn version(&self) -> &str {
        "0.1.0"
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        // Query the selected serial directly. `adb -s <serial> devices` is not
        // a valid connectivity check because `devices` is a global command.
        let state = self.run_adb_command(&["get-state"])?;

        if state.trim() != "device" {
            return Err(AdapterError::ConnectionFailed(format!(
                "Device {} not found",
                self.device_id
            )));
        }

        self.connected = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        self.connected = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected
    }

    fn simulator_id(&self) -> &str {
        &self.device_id
    }

    fn simulator_name(&self) -> &str {
        &self.device_name
    }

    async fn start_screenshot(&mut self) -> Result<Vec<u8>, AdapterError> {
        // Stream the PNG directly to avoid the extra device-file and pull round trip.
        let output = Command::new(&self.adb_path)
            .args(["-s", &self.device_id, "exec-out", "screencap", "-p"])
            .output()
            .map_err(|e| AdapterError::CommandFailed(format!("screencap failed: {}", e)))?;

        if !output.status.success() {
            return Err(AdapterError::CommandFailed(format!(
                "Screenshot command failed: {}",
                String::from_utf8_lossy(&output.stderr)
            )));
        }

        if output.stdout.is_empty() {
            return Err(AdapterError::CommandFailed(
                "Screenshot command returned no image data".to_string(),
            ));
        }

        Ok(output.stdout)
    }

    async fn start_screen_stream(
        &mut self,
        _quality: StreamQuality,
        _fps: u32,
    ) -> Result<ScreenStream, AdapterError> {
        // Validate device is connected and running
        if !self.is_connected() {
            return Err(AdapterError::NotConnected);
        }

        // Check device screen resolution
        let output = self.run_adb_command(&["shell", "wm", "size"])?;

        // Parse width and height from output (e.g., "1080x2400")
        let parts: Vec<&str> = output.split('x').collect();
        let (width, height) = if parts.len() == 2 {
            (
                parts[0].parse().unwrap_or(1080),
                parts[1].parse().unwrap_or(2400),
            )
        } else {
            (1080, 2400) // Default dimensions
        };

        Ok(ScreenStream {
            id: format!("android-stream-{}", uuid::Uuid::new_v4()),
            width,
            height,
        })
    }

    async fn stop_screen_stream(&mut self) -> Result<(), AdapterError> {
        // No cleanup needed for Android (commands are stateless)
        Ok(())
    }

    async fn send_touch_event(&mut self, event: TouchEventPayload) -> Result<(), AdapterError> {
        for touch in &event.touches {
            let x = touch.x as i32;
            let y = touch.y as i32;

            // Convert phase to string for matching
            let phase_str = format!("{:?}", touch.phase).to_lowercase();

            if phase_str.contains("began") || phase_str.contains("moved") {
                self.run_adb_shell_command(&format!("input tap {} {}", x, y))?;
            }
            // Ended and Cancelled phases don't need explicit commands
        }
        Ok(())
    }

    async fn send_gesture(&mut self, gesture: GesturePayload) -> Result<(), AdapterError> {
        match gesture.data {
            GestureData::Swipe {
                direction,
                distance,
            } => {
                if !distance.is_finite() || distance < 0.0 {
                    return Err(AdapterError::InvalidParameter(
                        "Swipe distance must be non-negative".into(),
                    ));
                }
                let (width, height) = self.screen_size()?;
                let (start_x, start_y) = (width / 2, height / 2);
                let distance = distance.round() as i32;
                let (end_x, end_y) = match direction {
                    SwipeDirection::Up => (start_x, (start_y - distance).max(0)),
                    SwipeDirection::Down => (start_x, (start_y + distance).min(height - 1)),
                    SwipeDirection::Left => ((start_x - distance).max(0), start_y),
                    SwipeDirection::Right => ((start_x + distance).min(width - 1), start_y),
                };
                self.run_adb_shell_command(&format!(
                    "input swipe {} {} {} {} 300",
                    start_x, start_y, end_x, end_y
                ))?;
            }
            GestureData::LongPress { x, y, duration_ms } => {
                self.run_adb_shell_command(&format!(
                    "input swipe {} {} {} {} {}",
                    x.round() as i32,
                    y.round() as i32,
                    x.round() as i32,
                    y.round() as i32,
                    duration_ms
                ))?;
            }
            GestureData::DoubleTap { x, y } => {
                let x = x.round() as i32;
                let y = y.round() as i32;
                self.run_adb_shell_command(&format!("input tap {} {}", x, y))?;
                self.run_adb_shell_command(&format!("input tap {} {}", x, y))?;
            }
            GestureData::Pinch { .. } | GestureData::Rotation { .. } => {
                return Err(AdapterError::NotSupported);
            }
        }
        Ok(())
    }

    async fn set_location(&mut self, location: GpsLocation) -> Result<(), AdapterError> {
        // Use the emulator console command to set its location.
        let lat = location.latitude;
        let lon = location.longitude;
        let alt = location.altitude.unwrap_or(0.0);

        self.run_adb_command(&[
            "emu",
            "geo",
            "fix",
            &lon.to_string(),
            &lat.to_string(),
            &alt.to_string(),
        ])?;
        Ok(())
    }

    async fn press_button(&mut self, button: DeviceButton) -> Result<(), AdapterError> {
        match button {
            DeviceButton::Home => {
                self.run_adb_shell_command("input keyevent KEYCODE_HOME")?;
            }
            DeviceButton::Back => {
                self.run_adb_shell_command("input keyevent KEYCODE_BACK")?;
            }
            DeviceButton::AppSwitcher => {
                self.run_adb_shell_command("input keyevent KEYCODE_APP_SWITCH")?;
            }
            DeviceButton::Power | DeviceButton::Lock => {
                self.run_adb_shell_command("input keyevent KEYCODE_POWER")?;
            }
            DeviceButton::RotateLeft => {
                self.run_adb_shell_command("settings put system accelerometer_rotation 0")?;
                self.run_adb_shell_command("settings put system user_rotation 3")?;
            }
            DeviceButton::RotateRight => {
                self.run_adb_shell_command("settings put system accelerometer_rotation 0")?;
                self.run_adb_shell_command("settings put system user_rotation 1")?;
            }
            DeviceButton::Shake => {
                if !self.device_id.starts_with("emulator-") {
                    return Err(AdapterError::NotSupported);
                }
                self.run_adb_command(&["emu", "sensor", "set", "acceleration", "8:0:0"])?;
                self.run_adb_command(&["emu", "sensor", "set", "acceleration", "-8:0:0"])?;
                self.run_adb_command(&["emu", "sensor", "set", "acceleration", "0:0:0"])?;
            }
            DeviceButton::VolumeUp => {
                self.run_adb_shell_command("input keyevent KEYCODE_VOLUME_UP")?;
            }
            DeviceButton::VolumeDown => {
                self.run_adb_shell_command("input keyevent KEYCODE_VOLUME_DOWN")?;
            }
            DeviceButton::Mute => {
                self.run_adb_shell_command("input keyevent KEYCODE_MUTE")?;
            }
            DeviceButton::Unlock => {
                // Turn screen on and unlock
                self.run_adb_shell_command("input keyevent KEYCODE_WAKEUP")?;
                self.run_adb_shell_command("input keyevent KEYCODE_MENU")?;
            }
            DeviceButton::Screenshot => {
                self.run_adb_shell_command("screencap -p /sdcard/screenshot.png")?;
            }
            DeviceButton::PowerOff => {
                if !self.device_id.starts_with("emulator-") {
                    return Err(AdapterError::NotSupported);
                }
                self.run_adb_command(&["emu", "kill"])?;
            }
            DeviceButton::PowerOn => {
                return Err(AdapterError::NotSupported);
            }
            _ => {
                return Err(AdapterError::NotSupported);
            }
        }
        Ok(())
    }

    async fn install_app(&mut self, _path: &Path) -> Result<(), AdapterError> {
        // TODO: Implement app installation using adb install
        Ok(())
    }

    async fn launch_app(&mut self, _bundle_id: &str) -> Result<(), AdapterError> {
        // TODO: Implement app launch using adb shell am start
        Ok(())
    }

    async fn terminate_app(&mut self, _bundle_id: &str) -> Result<(), AdapterError> {
        // TODO: Implement app termination using adb shell am force-stop
        Ok(())
    }

    async fn get_notifications(&mut self) -> Result<Vec<Notification>, AdapterError> {
        // TODO: Implement notification monitoring using adb shell dumpsys notification
        Ok(vec![])
    }

    async fn get_clipboard(&mut self) -> Result<String, AdapterError> {
        // `cmd clipboard` is available on Android 13+ (API 33).
        let out = self
            .run_adb_command(&["shell", "cmd clipboard get-text"])
            .map_err(|e| {
                AdapterError::CommandFailed(format!(
                    "Reading the clipboard needs Android 13+ ({})",
                    e
                ))
            })?;
        let text = out.trim_end_matches(['\r', '\n']);
        Ok(if text == "No primary clip" || text.starts_with("Unknown command") {
            String::new()
        } else {
            text.to_string()
        })
    }

    async fn set_clipboard(&mut self, content: &str) -> Result<(), AdapterError> {
        if content.len() > 32 * 1024 {
            return Err(AdapterError::InvalidParameter(
                "Clipboard text is limited to 32 KB".into(),
            ));
        }
        let command = format!("cmd clipboard set-text {}", shell_quote(content));
        let out = self.run_adb_command(&["shell", &command]).map_err(|e| {
            AdapterError::CommandFailed(format!("Setting the clipboard needs Android 13+ ({})", e))
        })?;
        if out.contains("Unknown command") || out.contains("Exception") {
            return Err(AdapterError::CommandFailed(
                "Setting the clipboard needs Android 13+".into(),
            ));
        }
        Ok(())
    }

    async fn transfer_file(
        &mut self,
        direction: TransferDirection,
        path: &Path,
    ) -> Result<Vec<u8>, AdapterError> {
        let path_str = path
            .to_str()
            .ok_or_else(|| AdapterError::InvalidParameter("Invalid path".into()))?;
        match direction {
            // Upload: `path` is a local file to push onto the device.
            TransferDirection::Upload => {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| AdapterError::InvalidParameter("Invalid file name".into()))?;
                let dir = device_dir_for(name);
                let dest = format!("{}/{}", dir, name);
                self.run_adb_command(&["shell", &format!("mkdir -p {}", shell_quote(dir))])?;
                self.run_adb_command(&["push", path_str, &dest])?;
                // Best effort: make it show up in Gallery / Files.
                let scan = format!(
                    "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d {}",
                    shell_quote(&format!("file://{}", dest))
                );
                let _ = self.run_adb_command(&["shell", &scan]);
                Ok(Vec::new())
            }
            // Download: `path` is a device path, returned as bytes.
            TransferDirection::Download => {
                let local = std::env::temp_dir()
                    .join(format!("simbridge-pull-{}", uuid_like_suffix()));
                let local_str = local.to_str().unwrap_or_default().to_string();
                let result = self
                    .run_adb_command(&["pull", path_str, &local_str])
                    .and_then(|_| {
                        std::fs::read(&local)
                            .map_err(|e| AdapterError::FileNotFound(e.to_string()))
                    });
                let _ = std::fs::remove_file(&local);
                result
            }
        }
    }

    async fn restart(&mut self) -> Result<(), AdapterError> {
        // TODO: Implement emulator restart
        Ok(())
    }

    async fn get_status(&mut self) -> Result<AdapterSimulatorStatus, AdapterError> {
        // TODO: Get actual emulator status
        Ok(AdapterSimulatorStatus {
            is_running: true,
            current_app: None,
            battery_level: Some(100.0),
            cpu_usage: 8.0,
            memory_usage: 2 * 1024 * 1024 * 1024,
        })
    }
}
