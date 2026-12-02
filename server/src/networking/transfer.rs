// Chunked client -> device file upload reassembly.

use base64::Engine;
use simbridge_shared::protocol::FileTransferPayload;
use std::collections::HashMap;
use uuid::Uuid;

/// Largest file accepted from a client.
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
/// Largest decoded chunk accepted.
pub const MAX_CHUNK_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_CHUNKS: u32 = 4096;
const MAX_PENDING: usize = 4;

struct PendingTransfer {
    simulator_id: String,
    file_name: String,
    file_size: u64,
    total_chunks: u32,
    next_index: u32,
    data: Vec<u8>,
}

pub enum ChunkOutcome {
    InProgress {
        chunk_index: u32,
    },
    Complete {
        simulator_id: String,
        file_name: String,
        data: Vec<u8>,
    },
}

/// Per-connection set of uploads in flight.
#[derive(Default)]
pub struct TransferManager {
    pending: HashMap<Uuid, PendingTransfer>,
}

impl TransferManager {
    pub fn abort(&mut self, id: &Uuid) {
        self.pending.remove(id);
    }

    /// Accept the next chunk of an upload. Chunks must arrive in order, which
    /// a single WebSocket guarantees. On any error the transfer is dropped.
    pub fn accept_chunk(&mut self, p: FileTransferPayload) -> Result<ChunkOutcome, String> {
        let id = p.transfer_id;
        let result = self.accept_inner(p);
        if result.is_err() {
            self.pending.remove(&id);
        }
        result
    }

    fn accept_inner(&mut self, p: FileTransferPayload) -> Result<ChunkOutcome, String> {
        let index = p.chunk_index.ok_or("missing chunk_index")?;
        let total = p.total_chunks.ok_or("missing total_chunks")?;
        let encoded = p.chunk_data.as_deref().ok_or("missing chunk_data")?;

        if index == 0 {
            if p.file_size > MAX_FILE_BYTES {
                return Err(format!(
                    "file is larger than the {} MB limit",
                    MAX_FILE_BYTES / 1024 / 1024
                ));
            }
            if total == 0 || total > MAX_TOTAL_CHUNKS {
                return Err("invalid total_chunks".into());
            }
            if !self.pending.contains_key(&p.transfer_id) && self.pending.len() >= MAX_PENDING {
                return Err("too many concurrent transfers".into());
            }
            let simulator_id = p.simulator_id.clone().ok_or("missing simulator_id")?;
            self.pending.insert(
                p.transfer_id,
                PendingTransfer {
                    simulator_id,
                    file_name: sanitize_file_name(&p.file_name),
                    file_size: p.file_size,
                    total_chunks: total,
                    next_index: 0,
                    data: Vec::with_capacity(p.file_size.min(MAX_FILE_BYTES) as usize),
                },
            );
        }

        let t = self
            .pending
            .get_mut(&p.transfer_id)
            .ok_or("unknown transfer; first chunk was not received")?;
        if index != t.next_index || total != t.total_chunks {
            return Err(format!("unexpected chunk {index}, wanted {}", t.next_index));
        }

        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| format!("invalid base64 chunk: {e}"))?;
        if bytes.len() > MAX_CHUNK_BYTES {
            return Err("chunk too large".into());
        }
        if (t.data.len() + bytes.len()) as u64 > t.file_size {
            return Err("received more data than file_size".into());
        }
        t.data.extend_from_slice(&bytes);
        t.next_index += 1;

        if t.next_index < t.total_chunks {
            return Ok(ChunkOutcome::InProgress { chunk_index: index });
        }

        let done = self.pending.remove(&p.transfer_id).expect("present above");
        if done.data.len() as u64 != done.file_size {
            return Err("file size mismatch after final chunk".into());
        }
        Ok(ChunkOutcome::Complete {
            simulator_id: done.simulator_id,
            file_name: done.file_name,
            data: done.data,
        })
    }
}

/// Reduce a client-supplied name to a safe single path component.
pub fn sanitize_file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let cleaned: String = last
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    let limited: String = trimmed.chars().take(100).collect();
    if limited.is_empty() {
        "upload.bin".to_string()
    } else {
        limited
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use simbridge_shared::protocol::TransferDirection;

    fn chunk(id: Uuid, idx: u32, total: u32, size: u64, data: &[u8]) -> FileTransferPayload {
        FileTransferPayload {
            transfer_id: id,
            simulator_id: Some("emulator-5554".into()),
            direction: TransferDirection::Upload,
            file_name: "../evil/a b.png".into(),
            file_size: size,
            chunk_data: Some(base64::engine::general_purpose::STANDARD.encode(data)),
            chunk_index: Some(idx),
            total_chunks: Some(total),
        }
    }

    #[test]
    fn sanitizes_names() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\x\\..\\a;b.png"), "a_b.png");
        assert_eq!(sanitize_file_name("..."), "upload.bin");
        assert_eq!(sanitize_file_name(".hidden"), "hidden");
    }

    #[test]
    fn reassembles_in_order() {
        let mut m = TransferManager::default();
        let id = Uuid::new_v4();
        assert!(matches!(
            m.accept_chunk(chunk(id, 0, 2, 4, b"ab")),
            Ok(ChunkOutcome::InProgress { chunk_index: 0 })
        ));
        match m.accept_chunk(chunk(id, 1, 2, 4, b"cd")) {
            Ok(ChunkOutcome::Complete { data, file_name, .. }) => {
                assert_eq!(data, b"abcd");
                assert_eq!(file_name, "a b.png");
            }
            _ => panic!("expected completion"),
        }
    }

    #[test]
    fn rejects_out_of_order_and_oversize() {
        let mut m = TransferManager::default();
        let id = Uuid::new_v4();
        assert!(m.accept_chunk(chunk(id, 1, 2, 4, b"ab")).is_err());
        assert!(m.accept_chunk(chunk(id, 0, 1, 3, b"abcd")).is_err());
        assert!(m
            .accept_chunk(chunk(Uuid::new_v4(), 0, 1, MAX_FILE_BYTES + 1, b"a"))
            .is_err());
    }
}
