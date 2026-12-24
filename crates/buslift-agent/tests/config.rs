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
