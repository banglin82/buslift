//! Config parsing tests.

use std::io::Write;

// Re-parse via a tiny duplicate of the public surface: the agent is a binary,
// so we exercise config parsing through the documented TOML shape using the
// same toml crate the binary uses.

#[test]
fn documented_config_parses() {
    let toml_src = r#"
[agent]
name = "buslift-lab-01"
passive_only = true

[adapter]
type = "replay"
channel = "A"
path = "capture.jsonl"

[decode]
validate = true
preserve_invalid = true

[offload]
sink = "jsonl"
subject = "mil1553.raw"
batch_size = 100
flush_interval_ms = 500

[observability]
log_format = "json"
metrics_addr = "0.0.0.0:9100"
otel_endpoint = "http://localhost:4317"
"#;
    let value: toml::Value = toml::from_str(toml_src).expect("config parses");
    assert_eq!(value["agent"]["name"].as_str(), Some("buslift-lab-01"));
    assert_eq!(value["adapter"]["type"].as_str(), Some("replay"));
    assert_eq!(value["offload"]["batch_size"].as_integer(), Some(100));
}

#[test]
fn agent_check_runs_on_default_config() {
    // Smoke test that the built binary accepts --check with a config file.
    let mut f = tempfile::NamedTempFile::new().unwrap();
    write!(
        f,
        "[agent]\nname = \"t\"\npassive_only = true\n[adapter]\ntype = \"mock\"\nchannel = \"A\"\n"
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_buslift-agent");
    let out = std::process::Command::new(bin)
        .arg(f.path())
        .arg("--check")
        .output()
        .expect("run agent --check");
    assert!(out.status.success(), "agent --check should succeed");
}

fn check(toml_src: &str) -> std::process::Output {
    let mut f = tempfile::NamedTempFile::new().unwrap();
    f.write_all(toml_src.as_bytes()).unwrap();
    std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(f.path())
        .arg("--check")
        .output()
        .expect("run agent --check")
}

fn assert_check_fails(toml_src: &str, expected: &str) {
    let out = check(toml_src);
    assert!(
        !out.status.success(),
        "--check should fail for:\n{toml_src}"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains(expected),
        "stderr lacks `{expected}`: {stderr}"
    );
}

const BASE: &str = "[agent]\nname = \"t\"\npassive_only = true\n\
                    [adapter]\ntype = \"mock\"\nchannel = \"A\"\n";

const OFFLOAD: &str = "batch_size = 10\nflush_interval_ms = 100\n";

#[test]
fn example_config_passes_check() {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/buslift-agent.example.toml");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_buslift-agent"))
        .arg(example)
        .arg("--check")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn check_rejects_unknown_layout() {
    assert_check_fails(
        &format!("{BASE}[offload]\nsink = \"jsonl\"\n{OFFLOAD}layout = \"tree\"\n"),
        "offload.layout",
    );
}

#[test]
fn check_rejects_invalid_split_by() {
    assert_check_fails(
        &format!("{BASE}[offload]\nsink = \"jsonl\"\n{OFFLOAD}split_by = \"planet\"\n"),
        "offload.split_by",
    );
}

#[test]
fn check_rejects_ch10_udp_without_bind() {
    assert_check_fails(
        "[agent]\nname = \"t\"\npassive_only = true\n\
         [adapter]\ntype = \"ch10-udp\"\nchannel = \"A\"\n",
        "adapter.bind",
    );
}

#[cfg(feature = "parquet")]
#[test]
fn check_rejects_parquet_without_path_or_split() {
    assert_check_fails(
        &format!("{BASE}[offload]\nsink = \"parquet\"\n{OFFLOAD}"),
        "offload.path",
    );
    let ok = check(&format!(
        "{BASE}[offload]\nsink = \"parquet\"\npath = \"out.parquet\"\n{OFFLOAD}"
    ));
    assert!(ok.status.success());
}

#[test]
fn check_rejects_replay_without_path_and_unknown_adapter() {
    assert_check_fails(
        "[agent]\nname = \"t\"\npassive_only = true\n\
         [adapter]\ntype = \"replay\"\nchannel = \"A\"\n",
        "adapter.path",
    );
    assert_check_fails(
        "[agent]\nname = \"t\"\npassive_only = true\n\
         [adapter]\ntype = \"usb\"\nchannel = \"A\"\n",
        "unsupported adapter type",
    );
}

#[test]
fn check_rejects_duplicate_stream_outputs() {
    let stream = |name: &str| {
        format!(
            "[[streams]]\nname = {name:?}\naircraft_id = \"tail-687\"\nflight_id = \"s1\"\n\
             type = \"mock\"\nchannel = \"A\"\n"
        )
    };
    assert_check_fails(
        &format!(
            "{BASE}[offload]\nsink = \"jsonl\"\n{OFFLOAD}{}{}",
            stream("a"),
            stream("b")
        ),
        "same output",
    );
}
