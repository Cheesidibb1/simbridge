import 'dart:async';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/foundation.dart' show kIsWeb;
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:geolocator/geolocator.dart';
import 'package:provider/provider.dart';

import '../models/client_payloads.dart';
import '../models/server_payloads.dart';
import '../models/simulator.dart';
import '../services/api_exception.dart';
import '../providers/connection_provider.dart';
import '../services/websocket_service.dart';
import '../widgets/device_button_bar.dart';
import '../widgets/metrics_chip.dart';
import '../widgets/notification_banner.dart';
import '../widgets/screen_mirror.dart';

class ControlScreen extends StatefulWidget {
  const ControlScreen({super.key});

  @override
  State<ControlScreen> createState() => _ControlScreenState();
}

class _ControlScreenState extends State<ControlScreen> {
  ErrorPayload? _lastShownError;

  @override
  void initState() {
    super.initState();
    // Prime the recordings sheet with whatever's already on the server.
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) context.read<ConnectionProvider>().requestRecordings();
    });
  }

  Future<void> _confirmDisconnect() async {
    final connection = context.read<ConnectionProvider>();
    final name = connection.currentSimulator?.name ?? 'this simulator';
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('Disconnect?'),
        content: Text('End the session with $name?'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(dialogContext, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(dialogContext, true),
            child: const Text('Disconnect'),
          ),
        ],
      ),
    );
    if (confirmed == true) {
      await connection.disconnect();
      if (mounted) Navigator.of(context).pop();
    }
  }

  void _showSheet(Widget child) {
    showModalBottomSheet(
      context: context,
      isScrollControlled: true,
      builder: (_) => child,
    );
  }

  @override
  Widget build(BuildContext context) {
    final connection = context.watch<ConnectionProvider>();

    // Surface each new server-side error as a one-shot snackbar.
    final error = connection.lastError;
    if (error != null && !identical(error, _lastShownError)) {
      _lastShownError = error;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text('${error.code.wire}: ${error.message}')),
        );
      });
    }

    final simulatorId = connection.currentSimulator?.id;

    return Scaffold(
      appBar: AppBar(
        title: Text(connection.currentSimulator?.name ?? 'Simulator'),
        actions: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Center(child: _ConnectionDot(state: connection.wsState)),
          ),
          IconButton(
            icon: const Icon(Icons.link_off_rounded),
            tooltip: 'Disconnect',
            onPressed: _confirmDisconnect,
          ),
        ],
      ),
      body: Column(
        children: [
          Expanded(
            child: Stack(
              children: [
                Positioned.fill(
                  child: ScreenMirror(
                    frameBytes: connection.latestFrame,
                    simulatorWidth: connection.frameWidth ??
                        connection.currentSimulator?.screenSize?.width ??
                        0,
                    simulatorHeight: connection.frameHeight ??
                        connection.currentSimulator?.screenSize?.height ??
                        0,
                    onTouches: connection.sendTouch,
                    onSwipe: simulatorId == null
                        ? null
                        : (direction, distance) => connection.sendGesture(
                              GesturePayload.swipe(
                                simulatorId: simulatorId,
                                direction: direction,
                                distance: distance,
                              ),
                            ),
                    onPinch: simulatorId == null
                        ? null
                        : (scale) => connection.sendGesture(
                              GesturePayload.pinch(
                                  simulatorId: simulatorId, scale: scale),
                            ),
                    onLongPress: simulatorId == null
                        ? null
                        : (x, y) => connection.sendGesture(
                              GesturePayload.longPress(
                                  simulatorId: simulatorId, x: x, y: y),
                            ),
                  ),
                ),
                Positioned(
                  top: 8,
                  left: 8,
                  child: MetricsChip(metrics: connection.latestMetrics),
                ),
                if (connection.notifications.isNotEmpty)
                  Positioned(
                    top: 8,
                    right: 8,
                    left: 88,
                    child: NotificationBanner(
                      notification: connection.notifications.first,
                      onDismiss: () => connection
                          .dismissNotification(connection.notifications.first),
                    ),
                  ),
              ],
            ),
          ),
          const Divider(height: 1),
          DeviceButtonBar(
            onPressed: connection.sendDeviceButton,
            isIosSimulator:
                connection.currentSimulator?.platform == SimulatorPlatform.ios,
            isAndroidEmulator:
              connection.currentSimulator?.id.startsWith('emulator-') ??
                false,
          ),
          const Divider(height: 1),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 8),
            child: Row(
              children: [
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: () => _showSheet(const _GpsSheet()),
                    icon: const Icon(Icons.location_on_outlined),
                    label: const Text('GPS'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: () => _showSheet(const _ClipboardSheet()),
                    icon: const Icon(Icons.content_paste_rounded),
                    label: const Text('Clip'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: () => _showSheet(const _FilesSheet()),
                    icon: const Icon(Icons.upload_file_rounded),
                    label: const Text('Files'),
                  ),
                ),
                const SizedBox(width: 8),
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: () => _showSheet(const _RecordingSheet()),
                    icon: const Icon(Icons.fiber_manual_record_rounded),
                    label: const Text('Record'),
                  ),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _ConnectionDot extends StatelessWidget {
  final WsConnectionState state;

  const _ConnectionDot({required this.state});

  Color get _color {
    switch (state) {
      case WsConnectionState.connected:
        return Colors.greenAccent;
      case WsConnectionState.connecting:
      case WsConnectionState.reconnecting:
        return Colors.orangeAccent;
      case WsConnectionState.disconnected:
        return Colors.redAccent;
    }
  }

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: state.name,
      child: Container(
        width: 10,
        height: 10,
        decoration: BoxDecoration(color: _color, shape: BoxShape.circle),
      ),
    );
  }
}

class _GpsSheet extends StatefulWidget {
  const _GpsSheet();

  @override
  State<_GpsSheet> createState() => _GpsSheetState();
}

class _GpsSheetState extends State<_GpsSheet> {
  final _latController = TextEditingController(text: '37.7749');
  final _lngController = TextEditingController(text: '-122.4194');
  bool _gettingLocation = false;
  String? _locationError;

  static const List<(String, double, double)> _presets = [
    ('San Francisco', 37.7749, -122.4194),
    ('New York', 40.7128, -74.0060),
    ('London', 51.5074, -0.1278),
    ('Tokyo', 35.6762, 139.6503),
  ];

  @override
  void dispose() {
    _latController.dispose();
    _lngController.dispose();
    super.dispose();
  }

  void _send() {
    final lat = double.tryParse(_latController.text.trim());
    final lng = double.tryParse(_lngController.text.trim());
    if (lat == null || lng == null) return;
    context.read<ConnectionProvider>().sendGps(latitude: lat, longitude: lng);
    Navigator.of(context).pop();
  }

  Future<void> _useCurrentLocation() async {
    if (_gettingLocation) return;
    setState(() {
      _gettingLocation = true;
      _locationError = null;
    });

    try {
      if (kIsWeb &&
          Uri.base.scheme != 'https' &&
          Uri.base.host != 'localhost' &&
          Uri.base.host != '127.0.0.1' &&
          Uri.base.host != '::1') {
        throw StateError(
          'Safari requires HTTPS for location. A website Allow setting cannot override this; open this app over HTTPS.',
        );
      }

      if (!kIsWeb) {
        if (!await Geolocator.isLocationServiceEnabled()) {
          throw StateError('Turn on location services and try again.');
        }

        var permission = await Geolocator.checkPermission();
        if (permission == LocationPermission.denied) {
          permission = await Geolocator.requestPermission();
        }
        if (permission == LocationPermission.denied ||
            permission == LocationPermission.deniedForever) {
          throw StateError('Allow location access in this device settings.');
        }
      }

      final position = await Geolocator.getCurrentPosition(
        desiredAccuracy: LocationAccuracy.high,
        timeLimit: const Duration(seconds: 20),
      );
      if (!mounted) return;
      _latController.text = position.latitude.toStringAsFixed(6);
      _lngController.text = position.longitude.toStringAsFixed(6);
    } on PermissionDeniedException {
      if (mounted) {
        setState(() {
          _locationError = kIsWeb
              ? 'Safari denied location. Check iPhone Settings > Privacy & Security > Location Services > Safari Websites. If this page uses a LAN http:// address, switch to HTTPS; site permission cannot override that requirement.'
              : 'Location permission was denied. Allow location access in this device settings.';
        });
      }
    } on TimeoutException {
      if (mounted) {
        setState(
            () => _locationError = 'Location lookup timed out. Try again.');
      }
    } catch (error) {
      if (mounted) {
        setState(() =>
            _locationError = error.toString().replaceFirst('Bad state: ', ''));
      }
    } finally {
      if (mounted) setState(() => _gettingLocation = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    return SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: EdgeInsets.only(
          left: 20,
          right: 20,
          top: 20,
          bottom: MediaQuery.of(context).viewInsets.bottom + 20,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Set GPS location',
                style: Theme.of(context).textTheme.titleMedium),
            const SizedBox(height: 12),
            FilledButton.icon(
              onPressed: _gettingLocation ? null : _useCurrentLocation,
              icon: _gettingLocation
                  ? const SizedBox.square(
                      dimension: 18,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.my_location_rounded),
              label: Text(
                  _gettingLocation ? 'Finding location...' : 'Use my location'),
            ),
            if (_locationError != null) ...[
              const SizedBox(height: 8),
              Text(
                _locationError!,
                style: TextStyle(color: Theme.of(context).colorScheme.error),
              ),
            ],
            const SizedBox(height: 12),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: _latController,
                    keyboardType: const TextInputType.numberWithOptions(
                        decimal: true, signed: true),
                    decoration: const InputDecoration(
                        labelText: 'Latitude', border: OutlineInputBorder()),
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: TextField(
                    controller: _lngController,
                    keyboardType: const TextInputType.numberWithOptions(
                        decimal: true, signed: true),
                    decoration: const InputDecoration(
                        labelText: 'Longitude', border: OutlineInputBorder()),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: _presets.map((preset) {
                final (label, lat, lng) = preset;
                return ActionChip(
                  label: Text(label),
                  onPressed: () {
                    _latController.text = lat.toString();
                    _lngController.text = lng.toString();
                  },
                );
              }).toList(),
            ),
            const SizedBox(height: 20),
            FilledButton.icon(
              onPressed: _send,
              icon: const Icon(Icons.send_rounded),
              label: const Text('Send to simulator'),
            ),
          ],
        ),
      ),
    );
  }
}

class _ClipboardSheet extends StatefulWidget {
  const _ClipboardSheet();

  @override
  State<_ClipboardSheet> createState() => _ClipboardSheetState();
}

class _ClipboardSheetState extends State<_ClipboardSheet> {
  final _controller = TextEditingController();
  ConnectionProvider? _connection;
  int _awaitedRevision = -1;
  bool _fetching = false;
  Timer? _fetchTimeout;

  @override
  void initState() {
    super.initState();
    _connection = context.read<ConnectionProvider>();
    _connection!.addListener(_onConnectionChanged);
  }

  @override
  void dispose() {
    _fetchTimeout?.cancel();
    _connection?.removeListener(_onConnectionChanged);
    _controller.dispose();
    super.dispose();
  }

  void _send() {
    if (_controller.text.isEmpty) return;
    context.read<ConnectionProvider>().sendClipboard(_controller.text);
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('Sent to the simulator clipboard.')),
    );
    Navigator.of(context).pop();
  }

  void _fetchFromSimulator() {
    final connection = context.read<ConnectionProvider>();
    _awaitedRevision = connection.clipboardRevision;
    setState(() => _fetching = true);
    connection.requestDeviceClipboard();
    _fetchTimeout?.cancel();
    _fetchTimeout = Timer(const Duration(seconds: 10), () {
      if (mounted && _fetching) {
        setState(() => _fetching = false);
        ScaffoldMessenger.of(context).showSnackBar(const SnackBar(
          content: Text('The simulator did not return its clipboard.'),
        ));
      }
    });
  }

  Future<void> _onConnectionChanged() async {
    final connection = _connection;
    if (!_fetching || connection == null) return;
    if (connection.clipboardRevision == _awaitedRevision) return;
    _fetchTimeout?.cancel();
    final text = connection.deviceClipboard ?? '';
    // Always show the text: browsers (Safari especially) may refuse to write
    // the clipboard outside a direct tap, so the user can copy it manually.
    var copied = false;
    try {
      await Clipboard.setData(ClipboardData(text: text));
      copied = text.isNotEmpty;
    } catch (_) {}
    if (!mounted) return;
    setState(() {
      _fetching = false;
      _controller.text = text;
    });
    ScaffoldMessenger.of(context).showSnackBar(SnackBar(
      content: Text(text.isEmpty
          ? 'The simulator clipboard is empty.'
          : copied
              ? 'Copied the simulator clipboard to this device.'
              : 'Touch and hold the text box to copy it.'),
    ));
  }

  Future<void> _pasteFromDevice() async {
    // Reading the clipboard programmatically is restricted in browsers:
    // Safari only allows it from a tap and shows its own "Paste" bubble, and
    // it is unavailable entirely when the page isn't a secure context (plain
    // http:// to a LAN server). Fail soft and point at the native paste menu.
    String? text;
    try {
      final data = await Clipboard.getData(Clipboard.kTextPlain);
      text = data?.text;
    } catch (_) {
      text = null;
    }
    if (!mounted) return;
    if (text != null && text.isNotEmpty) {
      setState(() => _controller.text = text!);
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text(
              'Couldn\'t read the clipboard here. Touch and hold the text box and choose Paste.'),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: EdgeInsets.only(
        left: 20,
        right: 20,
        top: 20,
        bottom: MediaQuery.of(context).viewInsets.bottom + 20,
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Sync clipboard',
              style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            maxLines: 3,
            decoration: InputDecoration(
              labelText: 'Text to send',
              border: const OutlineInputBorder(),
              suffixIcon: IconButton(
                icon: const Icon(Icons.content_paste_go_rounded),
                tooltip: 'Paste from this device',
                onPressed: _pasteFromDevice,
              ),
            ),
          ),
          const SizedBox(height: 20),
          Row(
            children: [
              Expanded(
                child: FilledButton.icon(
                  onPressed: _send,
                  icon: const Icon(Icons.send_rounded),
                  label: const Text('To simulator'),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: OutlinedButton.icon(
                  onPressed: _fetching ? null : _fetchFromSimulator,
                  icon: _fetching
                      ? const SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2))
                      : const Icon(Icons.download_rounded),
                  label: const Text('From simulator'),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _FilesSheet extends StatefulWidget {
  const _FilesSheet();

  @override
  State<_FilesSheet> createState() => _FilesSheetState();
}

class _FilesSheetState extends State<_FilesSheet> {
  bool _busy = false;
  String? _status;
  double? _progress;
  bool _isError = false;

  Future<void> _pick(FileType type) async {
    final connection = context.read<ConnectionProvider>();
    FilePickerResult? result;
    try {
      result = await FilePicker.platform
          .pickFiles(type: type, allowMultiple: true, withData: true);
    } catch (e) {
      if (mounted) {
        setState(() {
          _status = 'Could not open the picker: $e';
          _isError = true;
        });
      }
      return;
    }
    if (result == null || result.files.isEmpty || !mounted) return;
    final files = result.files;

    setState(() {
      _busy = true;
      _isError = false;
    });
    var sent = 0;
    try {
      for (final file in files) {
        final bytes = file.bytes;
        if (bytes == null) {
          throw ApiException('Could not read ${file.name}.');
        }
        setState(() {
          _status = 'Uploading ${file.name} (${sent + 1}/${files.length})';
          _progress = 0;
        });
        await connection.uploadFile(
          fileName: file.name,
          bytes: bytes,
          onProgress: (p) {
            if (mounted) setState(() => _progress = p);
          },
        );
        sent++;
      }
      if (mounted) {
        setState(() {
          _status = sent == 1 ? 'Sent ${files.first.name}.' : 'Sent $sent files.';
          _progress = null;
        });
      }
    } on ApiException catch (e) {
      if (mounted) {
        setState(() {
          _status = e.message;
          _isError = true;
          _progress = null;
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final isIos = context.select<ConnectionProvider, bool>(
        (c) => c.currentSimulator?.platform == SimulatorPlatform.ios);
    return Padding(
      padding: const EdgeInsets.all(20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text('Send files to simulator',
              style: Theme.of(context).textTheme.titleMedium),
          const SizedBox(height: 8),
          Text(
            isIos
                ? 'Photos, videos and contacts (.vcf) are added to the iOS Simulator. Up to 50 MB each.'
                : 'Images go to Pictures, videos to Movies, everything else to Download. Up to 50 MB each.',
            style: Theme.of(context).textTheme.bodySmall,
          ),
          const SizedBox(height: 16),
          Row(
            children: [
              Expanded(
                child: FilledButton.icon(
                  onPressed: _busy ? null : () => _pick(FileType.media),
                  icon: const Icon(Icons.photo_library_outlined),
                  label: const Text('Photos'),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: OutlinedButton.icon(
                  onPressed: _busy ? null : () => _pick(FileType.any),
                  icon: const Icon(Icons.folder_open_rounded),
                  label: const Text('Files'),
                ),
              ),
            ],
          ),
          if (_progress != null) ...[
            const SizedBox(height: 16),
            LinearProgressIndicator(value: _progress),
          ],
          if (_status != null) ...[
            const SizedBox(height: 12),
            Text(
              _status!,
              style: TextStyle(
                  color: _isError ? Theme.of(context).colorScheme.error : null),
            ),
          ],
        ],
      ),
    );
  }
}

class _RecordingSheet extends StatelessWidget {
  const _RecordingSheet();

  @override
  Widget build(BuildContext context) {
    return Consumer<ConnectionProvider>(
      builder: (context, connection, _) {
        final status = connection.recordingStatus;
        final isActive = status?.status == RecordingStatusValue.recording ||
            status?.status == RecordingStatusValue.paused;
        return Padding(
          padding: const EdgeInsets.all(20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text('Screen recording',
                  style: Theme.of(context).textTheme.titleMedium),
              const SizedBox(height: 12),
              Text(
                status != null
                    ? '${status.status.name} · ${status.durationSeconds}s · '
                        '${(status.fileSizeBytes / 1024).toStringAsFixed(0)} KB'
                    : 'No active recording.',
              ),
              const SizedBox(height: 20),
              Row(
                children: [
                  Expanded(
                    child: OutlinedButton.icon(
                      onPressed: isActive ? null : connection.startRecording,
                      icon: const Icon(Icons.fiber_manual_record_rounded,
                          color: Colors.red),
                      label: const Text('Start'),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: OutlinedButton.icon(
                      onPressed: isActive ? connection.stopRecording : null,
                      icon: const Icon(Icons.stop_rounded),
                      label: const Text('Stop'),
                    ),
                  ),
                ],
              ),
            ],
          ),
        );
      },
    );
  }
}
