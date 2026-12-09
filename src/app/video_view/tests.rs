use super::*;

#[test]
fn new_video_files_open_empty_and_use_the_video_icon() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerEmptyVideoTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = OwnedWindow(main_window(class)?);
    let mut app = App::new(window.0)?;
    app.detached = true;
    let root = std::env::temp_dir().join(format!("maker-empty-video-{}", std::process::id()));
    fs::create_dir(&root)?;
    app.root = Some(root.clone());
    app.sidebar = true;
    app.show_files("");

    let mp4 = root.join("README 클립.MP4");
    app.new_explorer_item(false)?;
    title(app.explorer.input, &file_name(&mp4));
    app.commit_explorer_edit()?;
    let index = app.active.unwrap();
    let view = app.documents[index].video.as_ref().unwrap();
    assert_eq!(fs::metadata(&mp4)?.len(), 0);
    let mp4_data = video_edit::project_path(Some(&root), &mp4);
    let project: serde_json::Value =
        serde_json::from_reader(fs::File::open(mp4_data.join("project.json"))?)?;
    assert_eq!(project["length"], 10.0);
    assert_eq!(project["clips"], serde_json::json!([]));
    assert!(app.list_items.iter().any(|item| matches!(item,
        ListItem::Folder { path, .. } if path == &root.join(".maker")
    )));
    assert!(view.empty && view.media.is_none() && view.token == 0);
    assert!(is_shown(view.panel.0) && is_shown(view.surface));
    assert!(
        view.buttons[..ACTIONS.len() - 1]
            .iter()
            .all(|&button| !is_shown(button))
    );
    assert!(is_shown(view.buttons[ACTIONS.len() - 1]));
    assert_eq!(view.status(), i18n::text("video.empty"));

    let icon = chrome::file_icon(Some(&mp4));
    assert_eq!(icon, chrome::file_icon(Some(Path::new("clip.webm"))));
    assert_ne!(icon, chrome::file_icon(Some(Path::new("clip.mp3"))));
    assert_ne!(icon, chrome::file_icon(Some(Path::new("clip.txt"))));
    let row = app
        .list_items
        .iter()
        .position(|item| matches!(item, ListItem::File(path, _) if path == &mp4))
        .unwrap();
    assert_eq!(send(app.list, LB_GETITEMDATA, row, 0) as usize & 255, icon);

    app.new_document()?;
    assert!(!is_shown(
        app.documents[index].video.as_ref().unwrap().panel.0
    ));
    let empty_tab = app.active.unwrap();
    let gif = root.join("empty.gif");
    assert!(app.save_blank_video(empty_tab, gif.clone())?);
    assert_eq!(app.active, Some(empty_tab));
    assert_eq!(fs::metadata(&gif)?.len(), 0);
    let gif_data = video_edit::project_path(Some(&root), &gif);
    assert!(gif_data.join("project.json").is_file());
    assert!(app.documents[empty_tab].video.as_ref().unwrap().empty);

    app.remove_document(index, false);
    app.open_path(&mp4)?;
    let view = app.documents[app.active.unwrap()].video.as_ref().unwrap();
    assert!(view.empty && view.media.is_none() && view.token == 0);
    drop(app);
    fs::remove_file(mp4)?;
    fs::remove_file(gif)?;
    for data in [mp4_data, gif_data] {
        fs::remove_file(data.join("project.json"))?;
        fs::remove_dir(data)?;
    }
    fs::remove_dir(root.join(".maker").join("video"))?;
    fs::remove_dir(root.join(".maker"))?;
    fs::remove_dir(root)
}

#[test]
fn animated_gif_plays_seeks_rewinds_and_releases_its_frame() -> io::Result<()> {
    let _ole = Ole::init()?;
    let class = "MakerGifPlaybackTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = OwnedWindow(main_window(class)?);
    let mut app = App::new(window.0)?;
    app.detached = true;
    let root = std::env::temp_dir().join(format!("maker-gif-playback-{}", std::process::id()));
    fs::create_dir(&root)?;
    app.root = Some(root.clone());
    app.sidebar = true;
    app.show_files("");

    let still = root.join("still.gif");
    let animated = root.join("animation.GIF");
    let palette = [255, 0, 0, 0, 0, 255];
    let first = gif::Frame {
        width: 2,
        height: 2,
        delay: 20,
        buffer: vec![0; 4].into(),
        ..Default::default()
    };
    let second = gif::Frame {
        width: 1,
        height: 1,
        left: 1,
        top: 1,
        delay: 30,
        buffer: vec![1].into(),
        ..Default::default()
    };
    for (path, frames) in [(&still, &[&first][..]), (&animated, &[&first, &second][..])] {
        let mut encoder =
            gif::Encoder::new(fs::File::create(path)?, 2, 2, &palette).map_err(io::Error::other)?;
        for frame in frames {
            encoder.write_frame(frame).map_err(io::Error::other)?;
        }
    }
    app.open_path(&still)?;
    assert!(app.documents[app.active.unwrap()].is_raster());
    app.open_path(&animated)?;
    let index = app.active.unwrap();
    let check_frame = |app: &mut App, color| -> io::Result<()> {
        let token = app.documents[index].video.as_ref().unwrap().token;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            app.video_event(token, gif_player::READY_EVENT);
            let view = app.documents[index].video.as_ref().unwrap();
            assert!(view.error.is_none(), "{:?}", view.error);
            let sample = |point| {
                rendered_pixel(point, |dc| {
                    view.paint_surface(dc, Rect::from_size(0, 0, 20, 20), PAINT.get().unwrap());
                })
            };
            let matches_color = |sample: u32, expected: u32| {
                (0..3).all(|channel| {
                    let shift = channel * 8;
                    ((sample >> shift) as u8).abs_diff((expected >> shift) as u8) <= 24
                })
            };
            let sampled = sample(Point { x: 15, y: 15 })?;
            if view.ready && matches_color(sampled, color) {
                assert!(matches_color(sample(Point { x: 5, y: 5 })?, rgb(255, 0, 0)));
                assert!((view.duration - 0.5).abs() < 0.001);
                return Ok(());
            }
            assert!(
                std::time::Instant::now() < deadline,
                "GIF frame sampled {sampled:#08x}, expected {color:#08x}"
            );
            thread::sleep(std::time::Duration::from_millis(4));
        }
    };
    let token = app.documents[index].video.as_ref().unwrap().token;
    app.video_event(token, OPEN_MEDIA);
    check_frame(&mut app, rgb(255, 0, 0))?;
    let surface = app.documents[index].video.as_ref().unwrap().surface;
    app.video_action(surface, Action::Play);
    thread::sleep(std::time::Duration::from_millis(240));
    app.video_tick();
    if app.documents[index].video.as_ref().unwrap().playing {
        app.video_action(surface, Action::Play);
    }
    check_frame(&mut app, rgb(0, 0, 255))?;

    app.video_action(surface, Action::Back);
    check_frame(&mut app, rgb(255, 0, 0))?;
    app.video_action(surface, Action::Forward);
    check_frame(&mut app, rgb(0, 0, 255))?;
    app.new_document()?;
    assert!(app.documents[index].video.as_ref().unwrap().gif.is_none());
    app.activate(index, false);
    let token = app.documents[index].video.as_ref().unwrap().token;
    app.video_event(token, OPEN_MEDIA);
    check_frame(&mut app, rgb(0, 0, 255))?;
    assert!(!app.documents[index].video.as_ref().unwrap().playing);

    let empty = root.join("empty.GIF");
    app.new_explorer_item(false)?;
    title(app.explorer.input, &file_name(&empty));
    app.commit_explorer_edit()?;
    let view = app.documents[app.active.unwrap()].video.as_ref().unwrap();
    assert!(view.empty && view.gif.is_none() && view.token == 0);
    assert_eq!(fs::metadata(&empty)?.len(), 0);
    assert_eq!(
        chrome::file_icon(Some(&empty)),
        chrome::file_icon(Some(Path::new("movie.mp4")))
    );

    drop(app);
    fs::remove_file(still)?;
    fs::remove_file(animated)?;
    fs::remove_file(&empty)?;
    let data = video_edit::project_path(Some(&root), &empty);
    fs::remove_file(data.join("project.json"))?;
    fs::remove_dir(data)?;
    fs::remove_dir(root.join(".maker").join("video"))?;
    fs::remove_dir(root.join(".maker"))?;
    fs::remove_dir(root)
}

#[test]
fn video_fits_wide_tall_and_minimum_panes() {
    let rect = |w, h| Rect::from_size(0, 0, w, h);
    assert_eq!(
        fit_video(rect(400, 400), (16, 9)),
        Some(RECT {
            left: 0,
            top: 87,
            right: 400,
            bottom: 312
        })
    );
    assert_eq!(
        fit_video(rect(800, 400), (9, 16)),
        Some(RECT {
            left: 287,
            top: 0,
            right: 512,
            bottom: 400
        })
    );
    assert_eq!(
        fit_video(rect(1, 1), (9, 16)),
        Some(RECT {
            left: 0,
            top: 0,
            right: 1,
            bottom: 1
        })
    );
    assert_eq!(fit_video(rect(0, 400), (16, 9)), None);
    assert_eq!(fit_video(rect(400, 400), (0, 0)), None);
}

#[test]
fn video_session_round_trips_position_rate_and_volume() {
    let mut volume = media_volume::Volume::default();
    volume.set(35);
    volume.toggle_mute();
    let original = Playback {
        position: 123.375,
        rate: 1.75,
        volume,
    };
    let (position, scroll) = original.store();
    let restored = Playback::restore(position, scroll);
    assert_eq!(restored.position, original.position);
    assert_eq!(restored.rate, original.rate);
    assert_eq!(restored.volume, original.volume);
    assert_eq!(restored.volume.output(), 0);
    let legacy = Playback::restore(Selection::default(), Point::default());
    assert_eq!(legacy.rate, 1.0);
    assert_eq!(legacy.volume, media_volume::Volume::default());
    let legacy_default = Playback::restore(
        Selection {
            start: 0,
            end: 1000,
        },
        Point { x: 100, y: 0 },
    );
    assert_eq!(legacy_default.volume, media_volume::Volume::default());
}

#[test]
#[ignore = "requires Media Foundation and MAKER_VIDEO_TEST_FILE, a local video longer than 22 seconds"]
fn video_native_playback_seek_resize_and_reopen() -> io::Result<()> {
    let path =
        PathBuf::from(std::env::var_os("MAKER_VIDEO_TEST_FILE").expect("video fixture path"));
    let _ole = Ole::init()?;
    let class = "MakerVideoPlaybackTest";
    setup(class, window_proc)?;
    chrome::register()?;
    terminal::register()?;
    let window = OwnedWindow(main_window(class)?);
    let mut app = App::new(window.0)?;
    app.detached = true;
    app.open_path(&path)?;
    APP.with_borrow_mut(|slot| *slot = Some(app));
    let result = (|| {
        show_main_window(window.0, false);
        let check = |predicate: &dyn Fn(&View) -> bool| {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
            loop {
                let mut message: Msg = unsafe { zeroed() };
                while unsafe { PeekMessageW(&mut message, 0, 0, 0, 1) } != 0 {
                    unsafe { DispatchMessageW(&message) };
                }
                let (matched, state) = with_app(|app| {
                    let view = app.documents[0].video.as_ref().unwrap();
                    (
                        predicate(view),
                        format!(
                            "ready={}, playing={}, position={}, seeking={:?}, error={:?}",
                            view.ready,
                            view.playing,
                            view.position(),
                            view.seeking,
                            view.error
                        ),
                    )
                })
                .unwrap();
                if matched {
                    break;
                }
                assert!(std::time::Instant::now() < deadline, "{state}");
                thread::sleep(std::time::Duration::from_millis(8));
            }
        };
        check(&|view| view.ready && view.duration > 22.0 && view.dimensions.0 > 0);
        let assert_centered = |view: &View| {
            assert_eq!(unsafe { GetParent(view.renderer) }, view.surface);
            let area = bounds(view.surface);
            let frame = relative_rect(view.renderer, view.surface);
            assert!(frame.width() > 0 && frame.height() > 0);
            assert!((frame.left - (area.right - frame.right)).abs() <= 1);
            assert!((frame.top - (area.bottom - frame.bottom)).abs() <= 1);
            assert!(frame.width() == area.width() || frame.height() == area.height());
            assert!(frame.width() <= area.width() && frame.height() <= area.height());
        };
        let default_volume = Settings::playback_volume();
        let (surface, renderer, timeline, panel, volume_slider) = with_app(|app| {
            let view = app.documents[0].video.as_ref().unwrap();
            assert_centered(view);
            assert_eq!(
                media_volume::RANGE.position(view.volume_slider),
                f64::from(default_volume)
            );
            (
                view.surface,
                view.renderer,
                view.timeline,
                view.panel.0,
                view.volume_slider,
            )
        })
        .unwrap();
        send(renderer, WM_LBUTTONDOWN, 1, 0);
        check(&|view| view.playing && view.position() > 0.2);
        let local_volume = if default_volume == 73 { 37 } else { 73 };
        media_volume::RANGE.set_position(volume_slider, f64::from(local_volume));
        send(panel, WM_HSCROLL, 0, volume_slider);
        with_app(|app| {
            let media = app.documents[0]
                .video
                .as_ref()
                .unwrap()
                .media
                .as_ref()
                .unwrap();
            assert!(
                unsafe { media.engine.GetReadyState() }
                    >= MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16
            );
            unsafe { media.engine.UpdateVideoStream(None, None, None) }.unwrap();
            let output = unsafe { media.engine.GetVolume() };
            assert!((output - f64::from(local_volume) / 100.0).abs() < 0.001);
            assert_eq!(Settings::playback_volume(), default_volume);
        });
        with_app(|app| app.video_action(surface, Action::Play));
        check(&|view| !view.playing);
        with_app(|app| {
            let view = app.documents[0].video.as_mut().unwrap();
            for (width, height) in [(900, 420), (320, 680)] {
                view.place_panel(Rect::from_size(25, 40, width, height), app.dpi);
                assert_centered(view);
            }
            app.layout_videos();
        });
        with_app(|app| app.video_action(surface, Action::Forward));
        check(&|view| view.seeking.is_none() && (10.0..12.0).contains(&view.position()));
        with_app(|app| app.video_action(surface, Action::Back));
        check(&|view| view.seeking.is_none() && view.position() < 2.0);
        let midpoint = bounds(timeline).width() / 2;
        send(timeline, WM_LBUTTONDOWN, 1, midpoint as isize);
        send(timeline, WM_LBUTTONUP, 0, midpoint as isize);
        check(&|view| {
            view.seeking.is_none() && (view.position() - view.duration / 2.0).abs() < 0.5
        });
        with_app(|app| {
            let view = app.documents[0].video.as_mut().unwrap();
            view.set_rate(1.5).unwrap();
            assert_eq!(
                unsafe { view.media.as_ref().unwrap().engine.GetPlaybackRate() },
                1.5
            );
            view.toggle_play().unwrap();
            let panel = view.panel.0;
            app.video_action(surface, Action::Fullscreen);
            let view = app.documents[0].video.as_ref().unwrap();
            let fullscreen = view.fullscreen.as_ref().unwrap().0;
            assert_eq!(unsafe { GetParent(panel) }, fullscreen);
            assert!(relative_rect(panel, fullscreen) == bounds(fullscreen));
            assert_centered(view);
            assert!(view.playing);
            app.video_action(surface, Action::Fullscreen);
            assert_eq!(unsafe { GetParent(panel) }, window.0);
            Ok::<_, io::Error>(())
        })
        .unwrap()?;
        let saved = with_app(|app| {
            let position = app.documents[0].video.as_ref().unwrap().position();
            app.new_document()?;
            let view = app.documents[0].video.as_ref().unwrap();
            assert!(view.media.is_none());
            app.activate(0, false);
            Ok::<_, io::Error>(position)
        })
        .unwrap()?;
        check(&|view| {
            view.ready
                && view.seeking.is_none()
                && !view.playing
                && view.playback.volume.output() == local_volume
                && (view.position() - saved).abs() < 0.5
        });
        Ok(())
    })();
    APP.with_borrow_mut(|slot| {
        slot.take();
    });
    if let Some(paint) = PAINT.take() {
        paint.release();
    }
    result
}
