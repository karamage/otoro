use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{Menu, MenuId, MenuItem, PredefinedMenuItem, Submenu};

pub struct AppMenu {
    pub menu: Menu,
    pub open_workspace: MenuId,
    pub new_workspace: MenuId,
    pub open_demo: MenuId,
    pub add_repo: MenuId,
    pub export_json: MenuId,
    pub save_backup: MenuId,
    pub palette: MenuId,
    pub analyze_all: MenuId,
    pub toggle_split: MenuId,
    pub toggle_inspector: MenuId,
    pub toggle_panel: MenuId,
    pub reload: MenuId,
    pub devtools: MenuId,
}

impl AppMenu {
    pub fn build() -> Self {
        let menu = Menu::new();

        // App menu (macOS)
        #[cfg(target_os = "macos")]
        {
            let app_menu = Submenu::new("Otoro", true);
            let _ = app_menu.append_items(&[
                &PredefinedMenuItem::about(Some("About Otoro"), None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::services(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::quit(Some("Quit Otoro")),
            ]);
            let _ = menu.append(&app_menu);
        }

        // File menu
        let open_ws_item = MenuItem::new(
            "Open Workspace…",
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyO)),
        );
        let new_ws_item = MenuItem::new(
            "New Workspace…",
            true,
            Some(Accelerator::new(
                Some(Modifiers::SUPER | Modifiers::SHIFT),
                Code::KeyN,
            )),
        );
        let open_demo_item = MenuItem::new("Open Demo Workspace", true, None);
        let add_repo_item = MenuItem::new(
            "Add Repository…",
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyN)),
        );
        let export_item = MenuItem::new(
            "Export Ontology JSON…",
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyE)),
        );
        let backup_item = MenuItem::new("Save SQLite Backup…", true, None);

        let file_menu = Submenu::new("File", true);
        let _ = file_menu.append_items(&[
            &open_ws_item,
            &new_ws_item,
            &open_demo_item,
            &PredefinedMenuItem::separator(),
            &add_repo_item,
            &PredefinedMenuItem::separator(),
            &export_item,
            &backup_item,
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::close_window(None),
        ]);
        let _ = menu.append(&file_menu);

        // Edit menu — essential on macOS so Cmd+C/V/X/A/Z work in WKWebView inputs
        let edit_menu = Submenu::new("Edit", true);
        let _ = edit_menu.append_items(&[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ]);
        let _ = menu.append(&edit_menu);

        // View menu
        let palette_item = MenuItem::new(
            "Command Palette",
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyP)),
        );
        let analyze_item = MenuItem::new(
            "Analyze All Repositories",
            true,
            Some(Accelerator::new(
                Some(Modifiers::SUPER | Modifiers::SHIFT),
                Code::KeyA,
            )),
        );
        let split_item = MenuItem::new("Toggle Split View", true, None);
        let inspector_item = MenuItem::new("Toggle Inspector", true, None);
        let panel_item = MenuItem::new("Toggle Activity Panel", true, None);
        let reload_item = MenuItem::new(
            "Reload",
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyR)),
        );
        let devtools_item = MenuItem::new(
            "Toggle Developer Tools",
            true,
            Some(Accelerator::new(
                Some(Modifiers::SUPER | Modifiers::ALT),
                Code::KeyI,
            )),
        );

        let view_menu = Submenu::new("View", true);
        let _ = view_menu.append_items(&[
            &palette_item,
            &analyze_item,
            &PredefinedMenuItem::separator(),
            &split_item,
            &inspector_item,
            &panel_item,
            &PredefinedMenuItem::separator(),
            &reload_item,
            &devtools_item,
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::fullscreen(None),
        ]);
        let _ = menu.append(&view_menu);

        // Window menu
        let window_menu = Submenu::new("Window", true);
        let _ = window_menu.append_items(&[
            &PredefinedMenuItem::minimize(None),
            &PredefinedMenuItem::maximize(None),
        ]);
        let _ = menu.append(&window_menu);

        Self {
            menu,
            open_workspace: open_ws_item.id().clone(),
            new_workspace: new_ws_item.id().clone(),
            open_demo: open_demo_item.id().clone(),
            add_repo: add_repo_item.id().clone(),
            export_json: export_item.id().clone(),
            save_backup: backup_item.id().clone(),
            palette: palette_item.id().clone(),
            analyze_all: analyze_item.id().clone(),
            toggle_split: split_item.id().clone(),
            toggle_inspector: inspector_item.id().clone(),
            toggle_panel: panel_item.id().clone(),
            reload: reload_item.id().clone(),
            devtools: devtools_item.id().clone(),
        }
    }
}
