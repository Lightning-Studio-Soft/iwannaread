//! Settings, Local AI, "Get a model": search Hugging Face, pick a file and
//! download it, sign in, remove what was downloaded. State and view; the work
//! is in `crate::hf` and the overlay (it runs the jobs and answers the
//! messages marked "Handled by the overlay").

use iced::widget::{Space, button, column, container, progress_bar, row, text, text_input};
use iced::{Background, Border, Element, Length};
use iwr_core::words::{mac_or, this_pc};
use iwr_local_ai::hf::{self, Fit, Hit, Repo, size_text};
use iwr_ui::sheet;
use iwr_ui::theme::Colors;

use crate::settings::{SettingsForm, SettingsMsg};

pub const HF_SEARCH_FIELD: &str = "settings-hf-search";
pub const HF_TOKEN_FIELD: &str = "settings-hf-token";

/// What the "Get a model" part shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HfUi {
    pub open: bool,
    pub query: String,
    pub hits: Vec<Hit>,
    pub searched: bool,
    /// What is being waited for ("Searching…").
    pub busy: Option<String>,
    pub repo: Option<Repo>,
    /// Free bytes on the disk models are saved to.
    pub free: Option<u64>,
    /// An answer or an error, in plain words.
    pub message: Option<String>,
    /// Who is signed in, once known.
    pub account: Option<String>,
    /// The OAuth app has a client id (the sign-in buttons show only then).
    pub oauth: bool,
    pub token_entry: String,
    pub live: crate::hf::Live,
}

impl HfUi {
    /// The state changes of the messages that need no work done.
    pub fn apply(&mut self, m: SettingsMsg) {
        match m {
            SettingsMsg::HfToggle => self.open = !self.open,
            SettingsMsg::HfQuery(q) => self.query = q,
            SettingsMsg::HfTokenEntry(t) => self.token_entry = t,
            SettingsMsg::HfSearch => {
                if !self.query.trim().is_empty() {
                    self.busy = Some("Searching Hugging Face…".into());
                    self.message = None;
                    self.repo = None;
                }
            }
            SettingsMsg::HfHits(r) => {
                self.busy = None;
                self.searched = true;
                match r {
                    Ok(h) => self.hits = h,
                    Err(e) => {
                        self.hits.clear();
                        self.message = Some(e);
                    }
                }
            }
            SettingsMsg::HfOpenRepo(_) => {
                self.busy = Some("Looking at the files…".into());
                self.message = None;
            }
            SettingsMsg::HfRepo(r) => {
                self.busy = None;
                match r {
                    Ok((repo, free)) => {
                        self.repo = Some(repo);
                        self.free = free;
                    }
                    Err(e) => self.message = Some(e),
                }
            }
            SettingsMsg::HfCloseRepo => self.repo = None,
            SettingsMsg::HfLive(l) => self.live = l,
            SettingsMsg::HfAccount(r, oauth) => {
                self.oauth = oauth;
                match r {
                    Ok(name) => self.account = name,
                    Err(e) => {
                        self.account = None;
                        self.message = Some(e);
                    }
                }
            }
            SettingsMsg::HfSaved(r) => match r {
                Ok(name) => {
                    self.account = Some(name);
                    self.token_entry.clear();
                    self.message = None;
                }
                Err(e) => self.message = Some(e),
            },
            SettingsMsg::HfSignedOut(r) => match r {
                Ok(()) => {
                    self.account = None;
                    self.message = Some(format!(
                        "Signed out. The token is deleted from {}.",
                        this_pc()
                    ));
                }
                Err(e) => self.message = Some(e),
            },
            SettingsMsg::HfRemoved(r) => {
                self.message = Some(r.unwrap_or_else(|e| e));
            }
            _ => {}
        }
    }
}

fn small<'a>(
    label: impl Into<String>,
    c: Colors,
    primary: bool,
    msg: Option<SettingsMsg>,
) -> Element<'a, SettingsMsg> {
    let mut b = button(text(label.into()).size(13))
        .padding([7.0, 12.0])
        .style(sheet::button_style(c, primary));
    if let Some(m) = msg {
        b = b.on_press(m);
    }
    b.into()
}

fn input<'a>(
    id: &'static str,
    placeholder: &'a str,
    value: &'a str,
    secure: bool,
    on_input: fn(String) -> SettingsMsg,
    on_submit: SettingsMsg,
    c: Colors,
) -> Element<'a, SettingsMsg> {
    text_input(placeholder, value)
        .id(id)
        .secure(secure)
        .padding([7.0, 10.0])
        .size(14.0)
        .style(sheet::input_style(c))
        .on_input(on_input)
        .on_submit(on_submit)
        .into()
}

fn note<'a>(s: impl Into<String>, c: Colors) -> Element<'a, SettingsMsg> {
    text(s.into()).size(12).color(c.muted).into()
}

impl SettingsForm {
    /// The button that opens the part, and the part when it is open.
    pub fn hf_controls<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        let hf = &self.hf;
        let toggle = small(
            if hf.open {
                "Get a model from Hugging Face ▾"
            } else {
                "Get a model from Hugging Face ▸"
            },
            c,
            false,
            Some(SettingsMsg::HfToggle),
        );
        let mut col = column![toggle].spacing(10);
        if !hf.open {
            return col.into();
        }
        col = col.push(self.hf_account(c));
        // Search.
        let go =
            (!hf.query.trim().is_empty() && hf.busy.is_none()).then_some(SettingsMsg::HfSearch);
        col = col.push(
            row![
                input(
                    HF_SEARCH_FIELD,
                    "search, like qwen3 or gemma",
                    &hf.query,
                    false,
                    SettingsMsg::HfQuery,
                    SettingsMsg::HfSearch,
                    c
                ),
                small("Search", c, true, go),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
        if let Some(b) = &hf.busy {
            col = col.push(note(b.clone(), c));
        }
        if let Some(m) = &hf.message {
            col = col.push(text(m.clone()).size(13).color(c.muted));
        }
        if let Some(d) = &hf.live.download {
            col = col.push(self.hf_progress(d, c));
        }
        match &hf.repo {
            Some(repo) => col = col.push(self.hf_repo(repo, c)),
            None if hf.searched
                && hf.hits.is_empty()
                && hf.busy.is_none()
                && hf.message.is_none() =>
            {
                col = col.push(note("Nothing found. Try another word.", c));
            }
            None => {
                for h in &hf.hits {
                    let gated = if h.gated {
                        "  ·  asks you to accept its terms"
                    } else {
                        ""
                    };
                    let line = row![
                        text(h.id.clone()).size(13),
                        Space::new().width(Length::Fill),
                        text(format!("{} downloads{gated}", count(h.downloads)))
                            .size(12)
                            .color(c.muted),
                    ]
                    .spacing(8);
                    col = col.push(
                        button(line)
                            .width(Length::Fill)
                            .padding([6.0, 10.0])
                            .style(sheet::button_style(c, false))
                            .on_press(SettingsMsg::HfOpenRepo(h.id.clone())),
                    );
                }
            }
        }
        col = col.push(self.hf_downloaded(c));
        container(col)
            .padding([10.0, 12.0])
            .width(Length::Fill)
            .style(move |_| container::Style {
                border: Border {
                    color: c.border,
                    width: 1.0,
                    radius: 8.0.into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
            .into()
    }

    fn hf_account<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        let hf = &self.hf;
        let mut col = column![text("Hugging Face account").size(14)].spacing(6);
        match &hf.account {
            Some(name) => {
                col = col.push(
                    row![
                        text(format!("Signed in as {name}")).size(13),
                        Space::new().width(Length::Fill),
                        small("Sign out", c, false, Some(SettingsMsg::HfSignOut)),
                    ]
                    .align_y(iced::Alignment::Center),
                );
            }
            None => {
                col = col.push(note(
                    "Not needed for most models. Signing in lets you download ones that ask you to accept terms, and raises the download limit.",
                    c,
                ));
                let signing = hf.live.sign_in.as_ref().is_some_and(|s| s.end.is_none());
                if hf.oauth {
                    let mut r = row![].spacing(8);
                    if signing {
                        r = r.push(small(
                            "Cancel sign-in",
                            c,
                            false,
                            Some(SettingsMsg::HfCancelSignIn),
                        ));
                    } else {
                        r = r.push(small(
                            "Sign in with Hugging Face",
                            c,
                            true,
                            Some(SettingsMsg::HfSignIn),
                        ));
                        r = r.push(small(
                            "Sign in with a code",
                            c,
                            false,
                            Some(SettingsMsg::HfSignInCode),
                        ));
                    }
                    col = col.push(r);
                }
                if let Some(s) = &hf.live.sign_in {
                    col = col.push(text(s.line.clone()).size(13).color(c.muted));
                    if let Some((code, _)) = &s.code {
                        col = col.push(text(code.clone()).size(22));
                    }
                }
                let save = (!hf.token_entry.trim().is_empty()).then_some(SettingsMsg::HfSaveToken);
                col = col.push(
                    row![
                        input(
                            HF_TOKEN_FIELD,
                            "or paste an access token",
                            &hf.token_entry,
                            true,
                            SettingsMsg::HfTokenEntry,
                            SettingsMsg::HfSaveToken,
                            c
                        ),
                        small("Use token", c, false, save),
                    ]
                    .spacing(8)
                    .align_y(iced::Alignment::Center),
                );
                col = col.push(note(
                    mac_or(
                        "Kept in your Keychain, never in a file.",
                        "Kept in your system keyring, never in a file.",
                    ),
                    c,
                ));
            }
        }
        col.into()
    }

    fn hf_repo<'a>(&'a self, repo: &'a Repo, c: Colors) -> Element<'a, SettingsMsg> {
        let hf = &self.hf;
        let mut col = column![
            row![
                text(repo.id.clone()).size(14),
                Space::new().width(Length::Fill),
                small("Back", c, false, Some(SettingsMsg::HfCloseRepo)),
            ]
            .align_y(iced::Alignment::Center)
        ]
        .spacing(6);
        let mut facts = Vec::new();
        if !repo.licence.is_empty() {
            facts.push(format!("Licence: {}", repo.licence));
        }
        if repo.gated {
            facts.push(if hf.account.is_some() {
                "Asks you to accept its terms on huggingface.co first".to_owned()
            } else {
                "Asks you to sign in and accept its terms on huggingface.co".to_owned()
            });
        }
        if let Some(free) = hf.free {
            facts.push(format!("{} free on this disk", size_text(free)));
        }
        if !facts.is_empty() {
            col = col.push(note(facts.join("  ·  "), c));
        }
        if repo.choices.is_empty() {
            col = col.push(note(
                "This repository has no model files iwannaread can run.",
                c,
            ));
        }
        let devices = self.local_found.devices.as_deref();
        let busy = crate::hf::downloading();
        for (i, ch) in repo.choices.iter().enumerate() {
            let fit = match hf::fit(devices, ch.bytes) {
                Fit::Yes => format!("fits {}", this_pc()),
                // No usable graphics card: the models fine on the processor run there.
                Fit::No(_) if no_card_but_fine(devices, &ch.main_file().path, ch.bytes) => {
                    format!("runs on {}'s processor", this_pc())
                }
                Fit::No(_) if no_card(devices) => {
                    "needs a graphics card (only the small model runs without one)".to_owned()
                }
                Fit::No(_) => mac_or(
                    "too big for this Mac's memory",
                    "too big for this PC's graphics card",
                )
                .to_owned(),
                Fit::Unknown => String::new(),
            };
            let fit_color = if fit.starts_with("fits") || fit.starts_with("runs on") {
                c.accent
            } else {
                c.muted
            };
            let go = (!busy).then_some(SettingsMsg::HfGet(i));
            col = col.push(
                row![
                    column![
                        text(format!("{}, {}", ch.label, size_text(ch.bytes))).size(13),
                        text(fit).size(12).color(fit_color),
                    ],
                    Space::new().width(Length::Fill),
                    small("Download", c, false, go),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        col.into()
    }

    pub(crate) fn hf_progress<'a>(
        &'a self,
        d: &'a crate::hf::Download,
        c: Colors,
    ) -> Element<'a, SettingsMsg> {
        let mut col = column![text(d.line.clone()).size(13)].spacing(6);
        if d.end.is_none() {
            col = col.push(
                progress_bar(0.0..=1.0, d.fraction())
                    .girth(8.0)
                    .style(move |_| progress_bar::Style {
                        background: Background::Color(c.border),
                        bar: Background::Color(c.accent),
                        border: Border {
                            radius: 4.0.into(),
                            ..Border::default()
                        },
                    }),
            );
            col = col.push(small(
                "Cancel the download",
                c,
                false,
                Some(SettingsMsg::HfCancel),
            ));
        }
        col.into()
    }

    fn hf_downloaded<'a>(&'a self, c: Colors) -> Element<'a, SettingsMsg> {
        let mut col = column![].spacing(6);
        if self.local_found.hf_models.is_empty() {
            return col.into();
        }
        col = col.push(text("Downloaded from Hugging Face").size(14));
        for (path, label, bytes) in &self.local_found.hf_models {
            col = col.push(
                row![
                    text(format!("{label}, {}", size_text(*bytes))).size(13),
                    Space::new().width(Length::Fill),
                    small(
                        "Remove the model",
                        c,
                        false,
                        Some(SettingsMsg::HfRemove(path.clone()))
                    ),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            );
        }
        col.into()
    }
}

/// Whether `devices` has no usable graphics card (none, or only a software renderer).
fn no_card(devices: Option<&[iwr_local_ai::devices::GpuDevice]>) -> bool {
    devices.is_some_and(|d| iwr_local_ai::devices::best(d).is_none())
}

/// No usable card, and the model file is one that runs on the processor.
fn no_card_but_fine(
    devices: Option<&[iwr_local_ai::devices::GpuDevice]>,
    file: &str,
    bytes: u64,
) -> bool {
    let name = std::path::Path::new(file)
        .file_name()
        .map_or(String::new(), |n| n.to_string_lossy().into_owned());
    devices.is_some_and(|d| {
        iwr_local_ai::devices::place(d, &name, bytes)
            == Ok(iwr_local_ai::devices::Placement::Processor)
    })
}

/// `315,627` as `316 thousand`, plainly.
fn count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{}k", n / 1000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_are_short() {
        assert_eq!(count(999), "999");
        assert_eq!(count(315_627), "315k");
        assert_eq!(count(2_500_000), "2.5M");
    }

    #[test]
    fn the_state_follows_the_messages() {
        let mut ui = HfUi::default();
        ui.apply(SettingsMsg::HfQuery("qwen".into()));
        ui.apply(SettingsMsg::HfSearch);
        assert!(ui.busy.is_some());
        ui.apply(SettingsMsg::HfHits(
            Err("Cannot reach Hugging Face.".into()),
        ));
        assert!(ui.busy.is_none() && ui.message.is_some() && ui.searched);
        ui.apply(SettingsMsg::HfHits(Ok(vec![])));
        ui.apply(SettingsMsg::HfSaved(Ok("ann".into())));
        assert_eq!(ui.account.as_deref(), Some("ann"));
        ui.apply(SettingsMsg::HfTokenEntry("hf_x".into()));
        ui.apply(SettingsMsg::HfSaved(Ok("ann".into())));
        assert!(
            ui.token_entry.is_empty(),
            "the pasted token is dropped once kept"
        );
        ui.apply(SettingsMsg::HfSignedOut(Ok(())));
        assert!(ui.account.is_none());
    }

    /// The ctl keys the e2e uses reach the Hugging Face messages.
    #[test]
    fn ctl_keys_reach_the_hugging_face_messages() {
        use crate::settings::SettingsForm;
        let p = |k: &str, v: &str| SettingsForm::parse_setting(k, v).unwrap();
        assert!(matches!(p("hf-open", "x"), SettingsMsg::HfToggle));
        assert!(matches!(p("local-choose", "x"), SettingsMsg::LocalChoose));
        assert!(
            matches!(p("local-get", "hy-mt3-1.8b"), SettingsMsg::LocalGet(i) if i == "hy-mt3-1.8b")
        );
        assert!(matches!(p("hf-search", "qwen"), SettingsMsg::HfFind(q) if q == "qwen"));
        assert!(matches!(p("hf-repo", "a/b"), SettingsMsg::HfOpenRepo(r) if r == "a/b"));
        assert!(matches!(p("hf-get", "Q4_K_M"), SettingsMsg::HfGetLabel(l) if l == "Q4_K_M"));
        assert!(matches!(p("hf-token", "t"), SettingsMsg::HfToken(_)));
        assert!(matches!(p("hf-signin", "x"), SettingsMsg::HfSignIn));
        assert!(matches!(
            p("hf-signin-code", "x"),
            SettingsMsg::HfSignInCode
        ));
        assert!(matches!(p("hf-signout", "x"), SettingsMsg::HfSignOut));
        assert!(matches!(
            p("hf-remove", "qwen3"),
            SettingsMsg::HfRemoveNamed(_)
        ));
    }

    /// Every model found on disk is pickable, the ones from Hugging Face by their file name.
    #[test]
    fn found_models_are_all_listed() {
        use crate::settings::SettingsForm;
        let stored = iwr_store::Settings::default();
        let mut form = SettingsForm::from_store(&stored);
        form.local_way = iwr_store::LocalWay::Managed;
        form.local_model.clear();
        form.local_found.files = vec![
            (
                "/m/hf/o--r/abc/Foo-Q4_K_M.gguf".into(),
                "Foo-Q4_K_M (Hugging Face)".into(),
                2_000_000_000,
            ),
            (
                "/m/lm/Bar.gguf".into(),
                "Bar (LM Studio)".into(),
                500_000_000,
            ),
        ];
        let labels: Vec<String> = form.local_choices().into_iter().map(|c| c.label).collect();
        assert_eq!(labels.len(), 2, "{labels:?}");
        assert!(
            labels[0].contains("Foo") && labels[0].contains("2.0 GB"),
            "{labels:?}"
        );
        assert!(
            labels[1].contains("Bar") && labels[1].contains("0.5 GB"),
            "{labels:?}"
        );
    }

    /// The token the user pastes is dropped from the form once it is kept, and the status
    /// never carries it.
    #[test]
    fn a_failed_token_check_keeps_the_entry_for_a_fix() {
        let mut ui = HfUi::default();
        ui.apply(SettingsMsg::HfTokenEntry("hf_typo".into()));
        ui.apply(SettingsMsg::HfSaved(Err(
            "Hugging Face did not accept that token.".into(),
        )));
        assert!(ui.account.is_none());
        assert_eq!(
            ui.message.as_deref(),
            Some("Hugging Face did not accept that token.")
        );
        assert_eq!(ui.token_entry, "hf_typo");
    }
}
