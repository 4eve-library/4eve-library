fn main() {
    // The app's own commands are listed so that only windows granted them may call them: the
    // launcher. Library windows show pages served by the local node and get no access.
    let commands = &[
        "messages",
        "settings",
        "set_language",
        "recent",
        "forget",
        "pick_folder",
        "pick_trust",
        "inspect",
        "check_copy",
        "open_library",
        "volunteer_state",
        "volunteer_start",
        "volunteer_limits",
        "volunteer_stop",
        "volunteer_copies",
        "volunteer_add",
        "volunteer_update",
        "volunteer_check",
        "volunteer_pause",
        "volunteer_remove",
    ];
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(commands))).expect("tauri build");
}
