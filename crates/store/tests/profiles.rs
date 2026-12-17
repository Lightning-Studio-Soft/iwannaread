//! Per-game profiles: get, put, list, persistence and fallback across
//! monitor layouts.

use iwr_core::Rect;
use iwr_store::{
    AnchorMode, DisplayMode, GameId, GameProfile, MonitorLayout, OutputDesc, ProfileError,
    ProfileKey, ProfileStore, ShowOriginal, StyleOverrides,
};

fn layout(width: f32) -> MonitorLayout {
    MonitorLayout::from_outputs(&[OutputDesc {
        name: "DP-1".into(),
        logical: Rect::new(0.0, 0.0, width, 1080.0),
        scale: 1.0,
    }])
}

fn key(game: &str, width: f32) -> ProfileKey {
    ProfileKey {
        game: GameId::Executable(game.into()),
        monitor_layout: layout(width),
    }
}

fn full_profile() -> GameProfile {
    GameProfile {
        anchor: AnchorMode::Cover,
        panel: Rect::new(40.0, 600.0, 1200.0, 160.0),
        ocr_region: Some(Rect::new(32.0, 590.0, 1216.0, 180.0)),
        style: StyleOverrides {
            mode: Some(DisplayMode::Cover),
            text_size: Some(38.5),
            background_opacity: Some(0.8),
            font: Some("Noto Serif CJK JP".into()),
            show_original: Some(ShowOriginal::Hover),
        },
        updated_unix_ms: 0,
    }
}

#[test]
fn put_get_list_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("iwannaread/profiles.toml");
    let mut store = ProfileStore::open(&path).unwrap();
    assert!(store.is_empty());

    store.put(key("vn.exe", 1920.0), full_profile()).unwrap();
    store
        .put(
            ProfileKey {
                game: GameId::AppId("org.example.Game".into()),
                monitor_layout: layout(2560.0),
            },
            GameProfile::new(AnchorMode::Follow, Rect::new(0.0, 0.0, 800.0, 120.0)),
        )
        .unwrap();
    store
        .put(
            ProfileKey {
                game: GameId::WindowClass("steam_app_42".into()),
                monitor_layout: layout(1920.0),
            },
            GameProfile::new(AnchorMode::Stay, Rect::new(10.0, 10.0, 300.0, 90.0)),
        )
        .unwrap();

    let got = store.get(&key("vn.exe", 1920.0)).unwrap();
    assert_eq!(got.anchor, AnchorMode::Cover);
    assert_eq!(got.ocr_region, full_profile().ocr_region);
    assert_eq!(got.style, full_profile().style);
    assert!(got.updated_unix_ms > 0);
    assert_eq!(store.list().count(), 3);

    let reopened = ProfileStore::open(&path).unwrap();
    let a: Vec<_> = store.list().collect();
    let b: Vec<_> = reopened.list().collect();
    assert_eq!(a, b, "the file holds exactly what memory holds");

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("anchor = \"cover\""), "{text}");
    assert!(
        text.contains("executable = \"vn.exe\"") || text.contains("game.executable"),
        "{text}"
    );
}

#[test]
fn find_falls_back_to_the_latest_layout_for_the_game() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = ProfileStore::open(dir.path().join("profiles.toml")).unwrap();
    let game = GameId::Executable("vn.exe".into());
    store
        .put(
            key("vn.exe", 1920.0),
            GameProfile::new(AnchorMode::Stay, Rect::new(1.0, 1.0, 10.0, 10.0)),
        )
        .unwrap();
    store
        .put(
            key("vn.exe", 2560.0),
            GameProfile::new(AnchorMode::Follow, Rect::new(2.0, 2.0, 20.0, 20.0)),
        )
        .unwrap();
    store
        .put(
            key("other.exe", 3840.0),
            GameProfile::new(AnchorMode::Cover, Rect::new(3.0, 3.0, 30.0, 30.0)),
        )
        .unwrap();

    let (k, p) = store.find(&game, &layout(1920.0)).unwrap();
    assert_eq!(k, &key("vn.exe", 1920.0), "exact layout wins");
    assert_eq!(p.anchor, AnchorMode::Stay);

    let (k, p) = store.find(&game, &layout(3840.0)).unwrap();
    assert_eq!(
        k,
        &key("vn.exe", 2560.0),
        "latest saved layout for this game"
    );
    assert_eq!(p.anchor, AnchorMode::Follow);

    assert!(
        store
            .find(&GameId::Executable("new.exe".into()), &layout(1920.0))
            .is_none()
    );
}

#[test]
fn replace_and_remove() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    let mut store = ProfileStore::open(&path).unwrap();
    store.put(key("a.exe", 1920.0), full_profile()).unwrap();
    let mut changed = full_profile();
    changed.anchor = AnchorMode::Follow;
    store.put(key("a.exe", 1920.0), changed).unwrap();
    assert_eq!(store.len(), 1);
    assert_eq!(
        store.get(&key("a.exe", 1920.0)).unwrap().anchor,
        AnchorMode::Follow
    );
    assert!(store.remove(&key("a.exe", 1920.0)).unwrap());
    assert!(!store.remove(&key("a.exe", 1920.0)).unwrap());
    assert!(ProfileStore::open(&path).unwrap().is_empty());
}

#[test]
fn rejects_bad_geometry_and_empty_ids_without_touching_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    let mut store = ProfileStore::open(&path).unwrap();
    let mut bad = full_profile();
    bad.panel.width = f32::NAN;
    assert!(matches!(
        store.put(key("a.exe", 1920.0), bad),
        Err(ProfileError::InvalidGeometry("panel"))
    ));
    let mut bad = full_profile();
    bad.ocr_region = Some(Rect::new(0.0, 0.0, -5.0, 1.0));
    assert!(matches!(
        store.put(key("a.exe", 1920.0), bad),
        Err(ProfileError::InvalidGeometry("ocr_region"))
    ));
    let empty = ProfileKey {
        game: GameId::Executable("  ".into()),
        monitor_layout: layout(1920.0),
    };
    assert!(matches!(
        store.put(empty, full_profile()),
        Err(ProfileError::EmptyGameId)
    ));
    assert!(store.is_empty());
    assert!(!path.exists());
}

#[test]
fn failed_write_leaves_memory_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    let mut store = ProfileStore::open(&path).unwrap();
    store.put(key("a.exe", 1920.0), full_profile()).unwrap();
    // Replace the file with a non-empty directory: the rename onto it fails.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir_all(path.join("blocker")).unwrap();

    let err = store.put(key("b.exe", 1920.0), full_profile());
    assert!(matches!(err, Err(ProfileError::Write { .. })), "{err:?}");
    assert!(
        store.get(&key("b.exe", 1920.0)).is_none(),
        "failed insert rolled back"
    );

    let mut changed = full_profile();
    changed.anchor = AnchorMode::Follow;
    assert!(store.put(key("a.exe", 1920.0), changed).is_err());
    assert_eq!(
        store.get(&key("a.exe", 1920.0)).unwrap().anchor,
        AnchorMode::Cover,
        "failed replace rolled back"
    );
    assert!(store.remove(&key("a.exe", 1920.0)).is_err());
    assert_eq!(store.len(), 1, "failed remove rolled back");
}

#[test]
fn refuses_a_newer_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("profiles.toml");
    std::fs::write(&path, "version = 7\n").unwrap();
    assert!(matches!(
        ProfileStore::open(&path),
        Err(ProfileError::TooNew { found: 7, .. })
    ));
}
