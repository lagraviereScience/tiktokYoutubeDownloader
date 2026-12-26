//! Safe ZIP archive packager for multi-video jobs.
//! Uses `Stored` (no re-compression) because MP4 files are already compressed,
//! validates archive entry names against Zip Slip, enables ZIP64, and honors cancellation.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// Package `(archive_entry_name, disk_path)` pairs into a single ZIP file at `zip_path`.
/// Runs synchronously — always invoke via `tokio::task::spawn_blocking`.
pub fn create_mp4_zip(
    entries: &[(String, PathBuf)],
    zip_path: &Path,
    cancelled: &AtomicBool,
) -> Result<u64, String> {
    let file = File::create(zip_path).map_err(|e| {
        tracing::error!(error = %e, "failed creating ZIP archive");
        "Failed to create ZIP archive.".to_owned()
    })?;
    let mut writer = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);

    let mut buffer = [0u8; 64 * 1024];

    for (entry_name, src_path) in entries {
        if cancelled.load(Ordering::Relaxed) {
            return Err("Cancelled".to_owned());
        }
        validate_entry_name(entry_name)?;

        writer.start_file(entry_name, options).map_err(|e| {
            tracing::error!(error = %e, "failed starting ZIP entry");
            "Failed to add video file to ZIP archive.".to_owned()
        })?;

        let mut src = File::open(src_path).map_err(|e| {
            tracing::error!(error = %e, "failed opening encoded MP4 for ZIP");
            "Failed to read processed video file.".to_owned()
        })?;

        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err("Cancelled".to_owned());
            }
            let read = src.read(&mut buffer).map_err(|e| {
                tracing::error!(error = %e, "failed reading MP4 chunk for ZIP");
                "Failed while packaging video file.".to_owned()
            })?;
            if read == 0 {
                break;
            }
            writer.write_all(&buffer[..read]).map_err(|e| {
                tracing::error!(error = %e, "failed writing ZIP chunk");
                "Failed while writing ZIP archive.".to_owned()
            })?;
        }
    }

    writer.finish().map_err(|e| {
        tracing::error!(error = %e, "failed finalizing ZIP archive");
        "Failed to finalize ZIP archive.".to_owned()
    })?;

    io::Result::Ok(
        std::fs::metadata(zip_path)
            .map(|m| m.len())
            .map_err(|_| "Failed to verify ZIP archive size.".to_owned())?,
    )
    .map_err(|e: io::Error| e.to_string())
}

fn validate_entry_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains('\0') {
        return Err("Invalid archive entry name.".to_owned());
    }
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err("Invalid archive entry path.".to_owned()),
    }
}
