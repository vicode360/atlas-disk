use super::*;

#[test]
fn accessible_picker_matrix() {
    for portuguese in [false, true] {
        for dark in [false, true] {
            for dpi in [1.0, 1.5, 2.0] {
                let ctx = Context::default();
                ctx.enable_accesskit();
                let mut app = Atlas::new(&ctx);
                app.drives = vec![Drive {
                    path: "D:\\".into(),
                    title: "Demo (D:)".into(),
                    capacity: 4096 * 100,
                    used: 4096 * 30,
                    fs: "NTFS".into(),
                }];
                lang::set(portuguese);
                apply_theme(&ctx, dark);
                app.motion = false;
                ctx.style_mut(|s| s.animation_time = 0.);
                let mut labels = vec![];
                for pass in 0..3 {
                    let mut input = RawInput {
                        screen_rect: Some(rect(0., 0., 700., 470.)),
                        ..Default::default()
                    };
                    input
                        .viewports
                        .get_mut(&ViewportId::ROOT)
                        .unwrap()
                        .native_pixels_per_point = Some(dpi);
                    if pass == 1 {
                        input.events.push(Event::Key {
                            key: Key::Tab,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: Modifiers::NONE,
                        });
                    }
                    let output = ctx.run(input, |c| app.render(c));
                    assert_eq!(output.pixels_per_point, dpi);
                    assert_eq!(ctx.style().animation_time, 0.);
                    assert_eq!(ctx.style().visuals.dark_mode, dark);
                    let update = output.platform_output.accesskit_update.unwrap();
                    for (_, node) in update.nodes {
                        if let Some(name) = node.label() {
                            if name.contains("Demo")
                                || name == tr("Choose folder", "Escolher pasta")
                            {
                                let bounds = node.bounds().expect("picker control bounds");
                                assert!(bounds.x0 >= 0. && bounds.x1 <= 700. * dpi as f64);
                                assert!(bounds.y0 >= 0. && bounds.y1 <= 470. * dpi as f64);
                                labels.push(name.to_owned());
                            }
                        }
                    }
                }
                assert!(ctx.memory(|m| m.focused().is_some()));
                assert!(labels.iter().any(|s| s.contains("Demo (D:)")));
                assert!(labels
                    .iter()
                    .any(|s| s == tr("Choose folder", "Escolher pasta")));
                assert!(app.picking && app.job.is_none());
            }
        }
    }
    lang::set(false);
}

#[test]
fn escape_cancels_each_removal_before_dispatch() {
    for mode in [removal::Mode::Trash, removal::Mode::Erase] {
        let ctx = Context::default();
        let mut app = Atlas::new(&ctx);
        app.action = Some(ItemDialog::Confirm(Target::default(), mode));
        let input = RawInput {
            events: vec![Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |c| app.render(c));
        assert!(app.action.is_none() && !app.live_manual_stale);
    }
}

#[test]
#[ignore = "Requires the hosted NTFS fixture with a denied directory"]
fn hosted_special_allocations() {
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_SPARSE_FILE,
    };
    let path = PathBuf::from(std::env::var_os("ATLAS_TEST_NTFS").unwrap());
    let tree = Shared::default();
    let stats = Stats::default();
    scan(&path, &stats, 3, &tree);
    let tree = tree.read().unwrap();
    assert!(tree.complete);
    assert_eq!(tree.files, 2);
    assert_eq!(stats.errors.load(Relaxed), 1);
    let issues = stats.issues.lock().unwrap();
    assert_eq!(issues[0].0, path.join("denied"));
    assert_eq!(issues[0].1, "Access denied by Windows");
    let item = |name: &str| {
        tree.branches[ROOT]
            .nodes
            .iter()
            .find(|n| &*n.name == name)
            .unwrap()
    };
    assert!(!tree.branches[item("denied").dir].fully_enumerated);
    for (name, flag) in [
        ("sparse.bin", FILE_ATTRIBUTE_SPARSE_FILE),
        ("compressed.bin", FILE_ATTRIBUTE_COMPRESSED),
    ] {
        let n = item(name);
        assert_ne!(n.attributes & flag, 0);
        assert_eq!(n.logical, 2 << 20);
        assert!(n.size < n.logical);
        assert_eq!(n.size, n.allocated);
    }
    assert_eq!(
        tree.size,
        item("sparse.bin").size + item("compressed.bin").size
    );
}
