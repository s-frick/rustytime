//! The crate as a library: an embedder supplies its own `rt server`.

#[test]
fn an_embedder_supplies_its_own_server() {
    let dir = std::env::temp_dir().join(format!("rustytime-lib-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = dir.join("config.toml");
    std::fs::write(&config, "[server]\ntoken = \"secret\"\n").unwrap();
    // The only test in this binary, so the process environment is ours.
    std::env::set_var("RT_CONFIG", &config);
    std::env::remove_var("RT_PROFILE");
    std::env::remove_var("RT_DATA");

    let mut served = None;
    rustytime::run_from(
        ["rt", "server", "--bind", "127.0.0.1:1"],
        |settings, bind| {
            served = Some((settings.server.token.clone(), bind.to_string()));
        },
    );

    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        served,
        Some((Some("secret".to_string()), "127.0.0.1:1".to_string()))
    );
}
