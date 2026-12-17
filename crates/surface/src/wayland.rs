//! Wayland probes for detection: which globals the compositor advertises, and
//! whether its blur is real.

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::ext_background_effect_manager_v1::{
    self, ExtBackgroundEffectManagerV1,
};

/// KDE's blur protocol. KWin creates this global only while its blur effect
/// is loaded, so its presence means the compositor blurs.
pub const KDE_BLUR: &str = "org_kde_kwin_blur_manager";
/// The upstream staging protocol. Its global alone means nothing (KWin 6.7
/// advertises it with its blur effect off): the manager's `capabilities`
/// event says whether the compositor blurs.
pub const EXT_BLUR: &str = "ext_background_effect_manager_v1";

/// What the compositor advertises.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Globals {
    /// Every global, as (interface, version).
    pub list: Vec<(String, u32)>,
    /// The `ext_background_effect_manager_v1` capability flags, read once
    /// after binding it; `None` without the global or without an event.
    pub ext_capabilities: Option<u32>,
}

/// The `blur` bit of `ext_background_effect_manager_v1.capabilities`.
const EXT_CAPABILITY_BLUR: u32 = 1;

fn capability_bits(flags: WEnum<ext_background_effect_manager_v1::Capability>) -> u32 {
    match flags {
        WEnum::Value(c) => c.bits(),
        WEnum::Unknown(bits) => bits,
    }
}

/// Probe state: the last capabilities the background-effect manager sent.
#[derive(Default)]
struct Probe {
    ext_capabilities: Option<u32>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Probe {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for Probe {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            state.ext_capabilities = Some(capability_bits(flags));
        }
    }
}

/// Connect to `$WAYLAND_DISPLAY`, list every global the compositor
/// advertises, and read the background-effect manager's capabilities when it
/// has one (they come on bind; one roundtrip brings them).
pub fn probe_globals() -> Result<Globals, String> {
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Probe>(&conn).map_err(|e| e.to_string())?;
    let list: Vec<(String, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .map(|g| (g.interface.clone(), g.version))
            .collect()
    });
    let mut probe = Probe::default();
    if list.iter().any(|(i, _)| i == EXT_BLUR) {
        let qh = queue.handle();
        if let Ok(manager) = globals.bind::<ExtBackgroundEffectManagerV1, _, _>(&qh, 1..=1, ()) {
            queue.roundtrip(&mut probe).map_err(|e| e.to_string())?;
            manager.destroy();
            let _ = conn.flush();
        }
    }
    Ok(Globals {
        list,
        ext_capabilities: probe.ext_capabilities,
    })
}

/// The advertised `zwlr_layer_shell_v1` version, or `None` when the compositor
/// has no layer-shell (GNOME, Weston).
pub fn probe_layer_shell() -> Result<Option<u32>, String> {
    Ok(layer_shell_version(&probe_globals()?.list))
}

pub fn layer_shell_version(globals: &[(String, u32)]) -> Option<u32> {
    globals
        .iter()
        .find(|(i, _)| i == "zwlr_layer_shell_v1")
        .map(|(_, v)| *v)
}

/// The blur protocol the overlay can ask for behind its backplates, best
/// first, counted only where the compositor blurs: KDE's (strength and
/// rounded regions; its global exists only while KWin's blur effect is
/// loaded), or the upstream staging one when its capabilities include blur.
pub fn blur_protocol(globals: &Globals) -> Option<&'static str> {
    let has = |p: &str| globals.list.iter().any(|(i, _)| i == p);
    if has(KDE_BLUR) {
        Some(KDE_BLUR)
    } else if has(EXT_BLUR)
        && globals
            .ext_capabilities
            .is_some_and(|f| f & EXT_CAPABILITY_BLUR != 0)
    {
        Some(EXT_BLUR)
    } else {
        None
    }
}

/// Why a blur protocol that is advertised is not used, for `probe` and logs.
pub fn blur_unused(globals: &Globals) -> Option<String> {
    let has = |p: &str| globals.list.iter().any(|(i, _)| i == p);
    if blur_protocol(globals).is_some() || !has(EXT_BLUR) {
        return None;
    }
    Some(match globals.ext_capabilities {
        Some(flags) => format!("{EXT_BLUR} advertised, capabilities {flags:#x} without blur"),
        None => format!("{EXT_BLUR} advertised, no capabilities event"),
    })
}

/// Follow the background-effect manager's capabilities for as long as the
/// compositor runs, on a thread with its own connection: `on_change(blurs)`
/// for the first event and every change after it (KWin sends one when its
/// blur effect is loaded or unloaded). `Err` when the compositor has no such
/// manager. The thread ends when the connection does (`on_change(false)`) or
/// when `on_change` returns `false`.
pub fn watch_ext_blur<F>(mut on_change: F) -> Result<std::thread::JoinHandle<()>, String>
where
    F: FnMut(bool) -> bool + Send + 'static,
{
    let conn = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Probe>(&conn).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let manager = globals
        .bind::<ExtBackgroundEffectManagerV1, _, _>(&qh, 1..=1, ())
        .map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("iwr-blur-watch".into())
        .spawn(move || {
            let _manager = manager;
            let mut probe = Probe::default();
            let mut last: Option<bool> = None;
            loop {
                if queue.blocking_dispatch(&mut probe).is_err() {
                    on_change(false);
                    return;
                }
                let now = probe.ext_capabilities.map(|f| f & EXT_CAPABILITY_BLUR != 0);
                if let Some(blurs) = now
                    && last != Some(blurs)
                {
                    last = Some(blurs);
                    if !on_change(blurs) {
                        return;
                    }
                }
            }
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn globals(names: &[&str], ext_capabilities: Option<u32>) -> Globals {
        Globals {
            list: names.iter().map(|n| ((*n).to_owned(), 1)).collect(),
            ext_capabilities,
        }
    }

    #[test]
    fn the_ext_global_alone_is_not_blur() {
        // KWin 6.7.5 with its blur effect off: the global, capabilities 0.
        let g = globals(&["zwlr_layer_shell_v1", EXT_BLUR], Some(0));
        assert_eq!(blur_protocol(&g), None);
        assert!(blur_unused(&g).is_some_and(|w| w.contains("without blur")));
        // No capabilities event at all is not blur either.
        assert_eq!(blur_protocol(&globals(&[EXT_BLUR], None)), None);
    }

    #[test]
    fn the_ext_global_with_the_blur_capability_blurs() {
        let g = globals(&[EXT_BLUR], Some(EXT_CAPABILITY_BLUR));
        assert_eq!(blur_protocol(&g), Some(EXT_BLUR));
        assert_eq!(blur_unused(&g), None);
    }

    #[test]
    fn kde_blur_wins_and_no_protocol_is_none() {
        assert_eq!(
            blur_protocol(&globals(&[EXT_BLUR, KDE_BLUR], Some(0))),
            Some(KDE_BLUR)
        );
        let sway = globals(&["zwlr_layer_shell_v1"], None);
        assert_eq!(blur_protocol(&sway), None);
        assert_eq!(blur_unused(&sway), None);
    }
}
