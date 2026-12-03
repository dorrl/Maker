use super::*;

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
        let default_volume = Settings::playback_volume();
        let (surface, timeline, panel, volume_slider) = with_app(|app| {
            let view = app.documents[0].video.as_ref().unwrap();
            assert_eq!(
                media_volume::RANGE.position(view.volume_slider),
                f64::from(default_volume)
            );
            (
                view.surface,
                view.timeline,
                view.panel.0,
                view.volume_slider,
            )
        })
        .unwrap();
        with_app(|app| app.video_action(surface, Action::Play));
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
