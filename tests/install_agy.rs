use serde_json::Value;

#[test]
fn plugin_assets_are_consistent() {
    let plugin: Value = serde_json::from_str(include_str!("../assets/agy/plugin.json")).unwrap();
    let config: Value =
        serde_json::from_str(include_str!("../assets/agy/mcp_config.json.in")).unwrap();
    assert_eq!(plugin["name"], "termuxrun");
    let server = &config["mcpServers"][plugin["name"].as_str().unwrap()];
    assert_eq!(server["command"], "__EXECUTABLE__");
    assert_eq!(server["args"][0], "mcp");
    let rules = include_str!("../assets/agy/rules/AGENTS.md");
    for name in ["run_command", "check_command", "cwd", "zerochat"] {
        assert!(rules.contains(name));
    }
}

#[test]
fn install_twice_then_remove() {
    use std::{fs, process::Command};
    let dir = std::env::temp_dir().join(format!("tr-install-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_termuxrun"))
            .env("HOME", &dir)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{:?}", out);
        out.stdout
    };
    let config: Value = serde_json::from_slice(&run(&["install", "--target", "json"])).unwrap();
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    let root = dir.join(".gemini/config/plugins/termuxrun");
    for _ in 0..2 {
        run(&["install", "--bashrc"]);
        let written: Value =
            serde_json::from_slice(&fs::read(root.join("mcp_config.json")).unwrap()).unwrap();
        assert_eq!(written, config);
        assert!(root.join("rules/AGENTS.md").exists());
        assert!(root.join("plugin.json").exists());
    }
    run(&["uninstall"]);
    assert!(!root.exists());
    assert_eq!(
        fs::read_to_string(dir.join(".bashrc"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    fs::remove_dir_all(dir).unwrap();
}
