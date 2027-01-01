//! Sink construction: kinds, output layouts/paths, and per-stream file sinks.

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use milstd1553_offload::{
    Batcher, JsonlSink, NormalizedEvent, RouterSink, Sink, SinkError, StreamKey,
    hive_partition_dir, sanitize_partition_value,
};

use crate::config::OffloadConfig;

/// A sink that can be moved into a spawned task.
pub(crate) type BoxedSink = Box<dyn Sink + Send>;

/// The kind of sink named by `offload.sink`. Unknown/scaffold names fall back
/// to JSONL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SinkKind {
    Jsonl,
    Stdout,
    Parquet,
    Arrow,
    ArrowStream,
    Ch10,
}

impl SinkKind {
    pub(crate) fn parse(sink: &str) -> Self {
        match sink {
            "stdout" => Self::Stdout,
            "parquet" => Self::Parquet,
            "arrow" => Self::Arrow,
            "arrow-stream" => Self::ArrowStream,
            "ch10" => Self::Ch10,
            _ => Self::Jsonl,
        }
    }

    /// Sinks that batch internally with `offload.batch_size` and therefore
    /// must not be wrapped in a [`Batcher`].
    pub(crate) fn batches_internally(self) -> bool {
        matches!(
            self,
            Self::Parquet | Self::Arrow | Self::ArrowStream | Self::Ch10
        )
    }

    /// Whether `sink` names a built-in (non-scaffold) sink.
    pub(crate) fn is_known_sink(sink: &str) -> bool {
        matches!(
            sink,
            "jsonl" | "stdout" | "parquet" | "arrow" | "arrow-stream" | "ch10"
        )
    }

    /// The file name used inside a Hive partition directory.
    pub(crate) fn file_name(self) -> String {
        match self {
            Self::Ch10 => "recording.ch10".to_string(),
            other => format!("events.{}", other.ext()),
        }
    }

    pub(crate) fn ext(self) -> &'static str {
        match self {
            Self::Jsonl | Self::Stdout => "jsonl",
            Self::Parquet => "parquet",
            Self::Arrow => "arrow",
            Self::ArrowStream => "arrows",
            Self::Ch10 => "ch10",
        }
    }

    /// Fail early when the sink needs a Cargo feature this build lacks.
    pub(crate) fn ensure_available(self) -> anyhow::Result<()> {
        match self {
            Self::Parquet if !cfg!(feature = "parquet") => anyhow::bail!(
                "sink = \"parquet\" requires buslift-agent built with `--features parquet`"
            ),
            Self::Arrow | Self::ArrowStream if !cfg!(feature = "arrow") => anyhow::bail!(
                "sink = \"{}\" requires buslift-agent built with `--features arrow`",
                if self == Self::Arrow {
                    "arrow"
                } else {
                    "arrow-stream"
                }
            ),
            _ => Ok(()),
        }
    }
}

/// Where a stream's output files live.
#[derive(Debug, Clone)]
pub(crate) enum Layout {
    /// `<base>/<route>.<ext>`; with a `stem` (one aircraft among several),
    /// `<base>/<stem>.<ext>` or `<base>/<stem>/<route>.<ext>`.
    Flat {
        stem: Option<String>,
        /// Flight identifier, used to give each `.ch10` flight its own file.
        flight: Option<String>,
    },
    /// `<base>/<col>=<val>/.../events.<ext>`, with the fixed `prefix`
    /// partitions first and the routing partition (if any) last.
    Hive { prefix: Vec<(&'static str, String)> },
}

/// The per-flight `.ch10` file: `<base>/aircraft_id=<a>/flight_id=<f>/
/// recording.ch10` (Hive) or `<base>/<a>_<f>.ch10` / `<base>/<f>.ch10` (flat).
pub(crate) fn ch10_flight_path(
    base: &Path,
    hive: bool,
    aircraft_id: Option<&str>,
    flight_id: &str,
) -> PathBuf {
    if hive {
        let mut parts = Vec::new();
        if let Some(aid) = aircraft_id {
            parts.push(("aircraft_id", aid));
        }
        parts.push(("flight_id", flight_id));
        hive_partition_dir(base, &parts).join("recording.ch10")
    } else if let Some(aid) = aircraft_id {
        base.join(format!(
            "{}_{}.ch10",
            sanitize_partition_value(aid),
            sanitize_partition_value(flight_id)
        ))
    } else {
        base.join(format!("{}.ch10", sanitize_partition_value(flight_id)))
    }
}

/// The single output file when events are not split by a stream key, or
/// `None` for the legacy flat layout (which uses `offload.path`/stdout).
pub(crate) fn single_file_path(base: &Path, layout: &Layout, kind: SinkKind) -> Option<PathBuf> {
    match layout {
        Layout::Flat {
            stem,
            flight: Some(flight),
        } if kind == SinkKind::Ch10 => Some(ch10_flight_path(base, false, stem.as_deref(), flight)),
        Layout::Flat { stem: None, .. } => None,
        Layout::Flat {
            stem: Some(stem), ..
        } => Some(base.join(format!("{}.{}", sanitize_partition_value(stem), kind.ext()))),
        Layout::Hive { prefix } => {
            let parts: Vec<(&str, &str)> = prefix.iter().map(|(c, v)| (*c, v.as_str())).collect();
            Some(hive_partition_dir(base, &parts).join(kind.file_name()))
        }
    }
}

/// The output file for one `split_by` route.
pub(crate) fn route_path(
    base: &Path,
    layout: &Layout,
    key: StreamKey,
    route: &str,
    kind: SinkKind,
) -> PathBuf {
    let ext = kind.ext();
    match layout {
        Layout::Flat { stem: None, .. } => {
            base.join(format!("{}.{ext}", sanitize_partition_value(route)))
        }
        Layout::Flat {
            stem: Some(stem), ..
        } => base
            .join(sanitize_partition_value(stem))
            .join(format!("{}.{ext}", sanitize_partition_value(route))),
        Layout::Hive { prefix } => {
            let mut parts: Vec<(&str, &str)> =
                prefix.iter().map(|(c, v)| (*c, v.as_str())).collect();
            parts.push((key.partition_name(), route));
            hive_partition_dir(base, &parts).join(kind.file_name())
        }
    }
}

pub(crate) fn create_file(path: &Path) -> Result<BufWriter<File>, SinkError> {
    let open = || -> std::io::Result<File> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        File::create(path)
    };
    open()
        .map(BufWriter::new)
        .map_err(|e| SinkError::Permanent(format!("cannot open {}: {e}", path.display())))
}

#[cfg(not(all(feature = "arrow", feature = "parquet")))]
fn unavailable(kind: SinkKind) -> SinkError {
    SinkError::Permanent(format!("sink `{kind:?}` is not available in this build"))
}

#[cfg_attr(
    not(any(feature = "arrow", feature = "parquet")),
    allow(unused_variables)
)]
pub(crate) fn build_file_sink(
    kind: SinkKind,
    batch_size: usize,
    writer: BufWriter<File>,
) -> Result<BoxedSink, SinkError> {
    match kind {
        SinkKind::Jsonl | SinkKind::Stdout => Ok(Box::new(JsonlSink::new(writer))),
        SinkKind::Ch10 => Ok(Box::new(milstd1553_offload::Ch10Sink::new(writer))),
        #[cfg(feature = "parquet")]
        SinkKind::Parquet => Ok(Box::new(
            milstd1553_offload::ParquetSink::try_new(writer)?.with_batch_size(batch_size),
        )),
        #[cfg(feature = "arrow")]
        SinkKind::Arrow => Ok(Box::new(
            milstd1553_offload::ArrowIpcSink::try_new_file(writer)?.with_batch_size(batch_size),
        )),
        #[cfg(feature = "arrow")]
        SinkKind::ArrowStream => Ok(Box::new(
            milstd1553_offload::ArrowIpcSink::try_new_stream(writer)?.with_batch_size(batch_size),
        )),
        #[cfg(not(feature = "parquet"))]
        SinkKind::Parquet => Err(unavailable(kind)),
        #[cfg(not(feature = "arrow"))]
        SinkKind::Arrow | SinkKind::ArrowStream => Err(unavailable(kind)),
    }
}

/// The legacy single stream: stdout, or `offload.path` for the file sinks.
pub(crate) fn open_legacy_single(
    kind: SinkKind,
    offload: &OffloadConfig,
) -> anyhow::Result<BoxedSink> {
    let batch_size = offload.batch_size;
    let path = offload.path.as_deref();
    match kind {
        SinkKind::Jsonl | SinkKind::Stdout => Ok(Box::new(JsonlSink::new(std::io::stdout()))),
        #[cfg(feature = "arrow")]
        SinkKind::ArrowStream if path.is_none() => Ok(Box::new(
            milstd1553_offload::ArrowIpcSink::try_new_stream(std::io::stdout())?
                .with_batch_size(batch_size),
        )),
        _ => {
            let path = path.ok_or_else(|| {
                anyhow::anyhow!(
                    "offload.path (or offload.split_by) is required for sink = \"{}\"",
                    offload.sink
                )
            })?;
            Ok(build_file_sink(
                kind,
                batch_size,
                create_file(Path::new(path))?,
            )?)
        }
    }
}

/// Build the offload sink described by the config for one stream.
///
/// - Without `split_by`: stdout (legacy flat `jsonl`/`stdout`), `offload.path`
///   (legacy flat file sinks), or the layout's single `events.<ext>` file.
/// - With `split_by`: one file per route key, fanned out by a [`RouterSink`].
pub(crate) fn open_sink(offload: &OffloadConfig, layout: &Layout) -> anyhow::Result<BoxedSink> {
    let kind = SinkKind::parse(&offload.sink);
    kind.ensure_available()?;
    let batch_size = offload.batch_size;
    let base = PathBuf::from(
        offload
            .split_dir
            .clone()
            .unwrap_or_else(|| "streams".to_string()),
    );
    if let Some(split_by) = offload.split_by.as_deref() {
        let key: StreamKey = split_by
            .parse()
            .map_err(|e: String| anyhow::anyhow!("offload.split_by: {e}"))?;
        std::fs::create_dir_all(&base)?;
        tracing::info!(split_by = %split_by, dir = %base.display(), "offloading to isolated per-stream files");
        let layout = layout.clone();
        let router = RouterSink::new(
            move |event: &NormalizedEvent| key.key_of(event),
            move |route: &str| {
                let path = route_path(&base, &layout, key, route, kind);
                build_file_sink(kind, batch_size, create_file(&path)?)
            },
        );
        return Ok(Box::new(router));
    }
    if kind == SinkKind::Stdout {
        return Ok(Box::new(JsonlSink::new(std::io::stdout())));
    }
    let legacy_path = kind == SinkKind::Ch10
        && matches!(layout, Layout::Flat { stem: None, .. })
        && offload.path.is_some();
    match single_file_path(&base, layout, kind).filter(|_| !legacy_path) {
        Some(path) => Ok(build_file_sink(kind, batch_size, create_file(&path)?)?),
        None => open_legacy_single(kind, offload),
    }
}

/// Wrap JSONL sinks in a [`Batcher`]; the columnar sinks already batch.
pub(crate) fn with_batching(sink: BoxedSink, offload: &OffloadConfig) -> BoxedSink {
    let kind = SinkKind::parse(&offload.sink);
    if !kind.batches_internally() && offload.batch_size > 1 {
        Box::new(Batcher::new(sink, offload.batch_size))
    } else {
        sink
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_build_expected_paths() {
        let base = Path::new("out");
        let hive = Layout::Hive {
            prefix: vec![
                ("aircraft_id", "tail-687".to_string()),
                ("flight_id", "../x".to_string()),
            ],
        };
        assert_eq!(
            single_file_path(base, &hive, SinkKind::Parquet).unwrap(),
            Path::new("out/aircraft_id=tail-687/flight_id=.._x/events.parquet")
        );
        assert_eq!(
            route_path(base, &hive, StreamKey::RtAddress, "3", SinkKind::Arrow),
            Path::new("out/aircraft_id=tail-687/flight_id=.._x/rt_address=3/events.arrow")
        );
        let flat = Layout::Flat {
            stem: None,
            flight: None,
        };
        assert!(single_file_path(base, &flat, SinkKind::Jsonl).is_none());
        assert_eq!(
            route_path(base, &flat, StreamKey::RtAddress, "3", SinkKind::Jsonl),
            Path::new("out/3.jsonl")
        );
        let stem = Layout::Flat {
            stem: Some("tail-1".to_string()),
            flight: None,
        };
        assert_eq!(
            single_file_path(base, &stem, SinkKind::Jsonl).unwrap(),
            Path::new("out/tail-1.jsonl")
        );
        assert_eq!(
            route_path(base, &stem, StreamKey::Bus, "A", SinkKind::Jsonl),
            Path::new("out/tail-1/A.jsonl")
        );
    }

    #[test]
    fn ch10_flight_paths_follow_layout() {
        let base = Path::new("out");
        assert_eq!(
            ch10_flight_path(base, true, Some("tail-687"), "s1"),
            Path::new("out/aircraft_id=tail-687/flight_id=s1/recording.ch10")
        );
        assert_eq!(
            ch10_flight_path(base, true, None, "s1"),
            Path::new("out/flight_id=s1/recording.ch10")
        );
        assert_eq!(
            ch10_flight_path(base, false, Some("tail-687"), "s1"),
            Path::new("out/tail-687_s1.ch10")
        );
        assert_eq!(
            ch10_flight_path(base, false, None, "s1"),
            Path::new("out/s1.ch10")
        );
    }
}
