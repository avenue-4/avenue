use super::*;

/// Reads preferences from the "Animation Recorder" section, using the keys "Name", "Rate", "Time", "Run", "Delete bitmaps when finished", "Output Directory", "GX Directory" and "Output Type".
/// Output Type is clamped to 0..=3.
/// A value that is not a number leaves the existing field unchanged, because the integer parse fails.
#[test]
fn read_preferences_keys_and_clamp() {
    let dir = std::env::temp_dir().join(format!("sc4_r7_o0_27_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ini = dir.join("rec.ini");
    std::fs::write(
        &ini,
        "[Animation Recorder]\nName=City\nRate=5\nTime=60\nRun=x7\nDelete bitmaps when finished=2\nOutput Directory=/o/\nGX Directory=/g/\nOutput Type=9\n",
    )
    .unwrap();
    let r = WinAnimationRecorder::new_zeroed();
    r.put_run(11);
    *r.ini_path.borrow_mut() = ini.to_string_lossy().into_owned();
    assert!(r.read_preferences());
    assert_eq!(&*r.name.borrow(), "City");
    assert_eq!(&*r.rate.borrow(), "5");
    assert_eq!(&*r.time.borrow(), "60");
    assert_eq!(r.run(), 11);
    assert_eq!(r.delete_bitmaps(), 1);
    assert_eq!(&*r.output_directory.borrow(), "/o/");
    assert_eq!(&*r.gx_directory.borrow(), "/g/");
    assert_eq!(r.output_type(), 3);
    std::fs::write(&ini, "[Animation Recorder]\nOutput Type=-4\nRun= 12\n").unwrap();
    assert!(r.read_preferences());
    assert_eq!(r.output_type(), 0);
    assert_eq!(r.run(), 12);
    let _ = std::fs::remove_dir_all(&dir);
}
