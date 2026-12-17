# UX and Interaction Design for a Movable, Unobtrusive Real-Time Translation Overlay (VNs, games, e-readers, manga, general screen text) — as of October 2026

Notes on what the evidence is: the numbers below come from published guidelines (Xbox Accessibility Guidelines, Game Accessibility Guidelines, Netflix, BBC, WCAG 2.2, NN/g, a CHI 2023 study). Where a claim comes from a vendor or marketing page, or from a search-engine summary rather than a page I fetched, the bullet says so. Everything under "Inferences" is design recommendation or opinion that I drew from the findings. It is not itself evidence.

Research limits: the web-search budget for this session ran out partway through. Several primary pages could not be fetched: bbc.co.uk was blocked, docs.lunatranslator.org gave SSL errors, and Apple HIG pages render with JavaScript. These are listed under Gaps.

---

## 1. How do existing tools present translations and let users move them?

### Takeaway
The tools fall into three groups:
- **Floating "extra window"** (LunaTranslator, Textractor-style windows, Torii's text overlay, macOS and Windows Live Captions in floating mode): a frameless panel that is always on top. Its chrome hides until hovered, and it has a click-through toggle.
- **Docked bar** (Windows Live Captions above or below the screen, which reserves screen space).
- **In-place replacement** (Google Lens, Torii's image overlay, manga translators, Decky Translator): translated text is painted over the source, either on colour blocks or on an inpainted background.

Gaming overlays (Steam, Xbox Game Bar, Discord) share one vocabulary: **pin**, **opacity**, **click-through** and **lock**. Game Bar keeps a separate opacity setting for each interaction state.

### Cited Findings
**LunaTranslator (the most feature-rich VN tool):**
- The translation window has a toolbar that auto-hides. "When the toolbar is not locked, it will automatically hide when the mouse moves away, and will reappear when the mouse enters the window." A "Lock Toolbar" button keeps it always visible. — [LunaTranslator docs: Tool Buttons (search summary)](https://docs.lunatranslator.org/en/alltoolbuttons.html); same content in [repo docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- Mouse click-through: the "translation window will not respond to mouse clicks, but will pass the click event to the underlying window". When click-through is on and the toolbar is unlocked, "the toolbar will only be displayed when the mouse moves to a specific area." — [LunaTranslator Tool Buttons](https://docs.lunatranslator.org/en/alltoolbuttons.html); [repo docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- "Window background transparency" sets the window's opacity to 0 in one click, and at opacity 0 the mouse also passes through. — [LunaTranslator Tool Buttons (search summary)](https://docs.lunatranslator.org/en/alltoolbuttons.html)
- The toolbar has about 39 optional buttons. These include Move ("Drag the translation window"), Bind to Window ("many features depend on this button to be set first"), Window Always On Top, Show/Hide Original Text, Show/Hide History Text, Select OCR Region, Show/Hide Region Border, "Perform OCR Again … at the original location without having to re-select", Selectable text, Look Up Word, Mute Game, Window Zoom (via Magpie) and Read Aloud. All of them can be shown or hidden under Display Settings → Tool Buttons. — [repo docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- LunaTranslator also supports "embedded translation", which writes the translation directly into some games for an immersive experience. — [LunaTranslator GitHub README](https://github.com/HIllya51/LunaTranslator) → [docs: embedtranslate](https://docs.lunatranslator.org/zh/embedtranslate.html)
- A user asked for mouse-wheel history navigation in the translation window "like Textractor": scroll up for earlier lines, return to live text on reaching the newest, reset when new text arrives. The reason given was that this breaks reading flow less than opening a separate history panel. — [LunaTranslator issue #2233](https://github.com/HIllya51/LunaTranslator/issues/2233)
- Third-party summaries describe LunaTranslator as the most versatile tool, but its setup is complex and "requires patience". — [airmore.ai roundup (secondary, low authority)](https://airmore.ai/ai-game-translation-tools.html)

**Translumo:**
- Hotkeys: Alt+Q selects the capture area, "~" starts translation, Alt+T shows or hides the translation window, Alt+G opens settings. The game must run borderless or windowed, because exclusive fullscreen stops the overlay from showing. It runs several OCR engines and uses an ML model to score their results and pick the best. — [Translumo README](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md)
- The setting "Do not capture translation window" makes OCR ignore Translumo's own window. That lets the translation sit directly over the source and replace words on screen in real time. — [choge-blog Translumo guide (search summary)](https://www.choge-blog.com/hobby/translumo/)

**Torii (commercial VN OCR translator):**
- The user places the OCR window directly over the game's dialogue box. Its orange border "only shows on hover, so it stays out of your way." — [Torii VN page](https://toriitranslate.com/visualnovel)
- There are two output modes. The image overlay uses "AI inpainting to paint the translation into the game's artwork, with no box around it". The text overlay shows translations "in a clean floating window". Font, size, colour, stroke and background opacity can all be styled "to match any game's look". Auto-translate means "every new line is translated the moment it appears". — [Torii VN page](https://toriitranslate.com/visualnovel) (vendor marketing)

**Google Lens / Translate "translate in place":**
- Lens first covered the original text with "color blocks" and drew the translation on top. Its AR Translate upgrade uses Magic Eraser technology to remove the original text, so "translated text will match the original style". It was described as working "in 100 milliseconds on both screenshots and live in the Google Lens camera". — [9to5Google, Dec 2022](https://9to5google.com/2022/12/05/google-lens-translate-camera/)
- Apple Live Text: on iOS 15+, tap the Live Text button, then Translate, in Photos or Camera. — [Apple Support 120004](https://support.apple.com/120004)

**OS live captions:**
- Windows 11 Live Captions positions are "Above screen, Below screen, or Overlaid on screen". When docked, captions sit in reserved space. When floating, users can "reposition as needed to avoid obscuring other apps". Win+Ctrl+L toggles captions. There are built-in caption styles plus custom ones. On Copilot+ PCs it translates from 40+ languages into English (and 27 into Simplified Chinese). — [Microsoft Support: Use live captions](https://support.microsoft.com/accessibility/windows/use-live-captions-to-better-understand-audio)
- Older Windows 11 builds called the options Top (the default), Bottom, and "Floating on screen", which can be dragged anywhere. — [ElevenForum tutorial](https://www.elevenforum.com/t/change-live-captions-bar-position-and-size-on-screen-in-windows-11.4721/)
- macOS Live Captions: "You can resize the Live Captions window by dragging any edge, and change its position on the screen." The menu-bar icon has "Restore Default Position". The window **auto-hides when no audio is detected**, unless "Keep Onscreen" is chosen. Font, size, text colour and background colour are set in System Settings. — [Apple Support: Use Live Captions on Mac](https://support.apple.com/guide/mac-help/use-live-captions-mchldd11f4fd/mac)

**Gaming overlays:**
- Steam overlay (2023): users can "pin windows so that they stay visible when you close the Steam in-game overlay". Opacity is adjustable "so you won't have to block off a chunk of your screen". Notes are saved per game. — [PCGamesN](https://www.pcgamesn.com/steam/in-game-overlay-update)
- Xbox Game Bar: pinned widgets can be set to click-through so "all mouse activity will go through a pinned widget and straight to the underlying game". There are **two opacity sliders, one for "Pinned (click-through enabled)" and one for "Pinned (click-through disabled)"**, each from 0 (solid) to 100 (fully transparent). — [ElevenForum: Game Bar widget transparency](https://www.elevenforum.com/t/adjust-transparency-of-xbox-game-bar-pinned-widgets-in-windows-11.14550)
- Discord overlay: users can pin text and voice widgets and set opacity. The overlay is locked by default with **Shift+`**, which can be rebound, and "Toggle overlay lock" can be assigned as a keybind. — [How-To Geek](https://www.howtogeek.com/663465/how-to-enable-and-customize-discords-in-game-overlay/); [Discord community request for a pin/unpin keybind](https://support.discord.com/hc/en-us/community/posts/360040333412-Keybind-to-pin-unpin-overlay)

**Picture-in-picture:**
- On iPhone, the PiP window shrinks to a screen corner and can be dragged to another corner. It can be hidden by dragging it off the left or right edge. — [Apple Support (PiP)](https://support.apple.com/en-ph/guide/ipod-touch/iphcc3587b5d/ios)
- Android bubbles: long-press starts a drag and shows a dismiss target at the bottom. Near the target the bubble is "pulled towards it and sticks to it" (`MagnetizedObject` / `MagneticTarget`). Released elsewhere, it animates back. — [AOSP Launcher3 commit](https://android.googlesource.com/platform/packages/apps/Launcher3/+/eceb797d2f%5E%21/)

**Hover/lookup tools:**
- YomiNinja runs OCR on the screen or a window and shows the extracted text over the original content, so pop-up dictionaries (Yomitan, 10ten) can look words up. It runs on Windows, Linux and macOS. — [YomiNinja GitHub](https://github.com/matt-m-o/YomiNinja)
- Yomitan scans text while a modifier key is held (Shift by default). Middle-mouse scanning, auto-hide and a scan delay are configurable. — [Yomichan welcome page (predecessor)](https://git.foosoft.net/alex/yomichan/raw/branch/master/ext/welcome.html)

### Inferences
- Users of these tools already understand four primitives: **pin, opacity, click-through and lock**. Use those words, or close equivalents, rather than inventing new ones.
- Game Bar's two opacity values, one per interaction state, map well onto our "locked/click-through" and "editing" states: show the box more strongly while it is being moved and more faintly while the user plays.
- macOS Live Captions shows three cheap, high-value behaviours: a **"Restore default position"** reset, **auto-hide when there is nothing to show**, and resizing from any edge.
- The VN tools that work best (LunaTranslator, Torii) treat "put the box on top of the dialogue box" as a first-class workflow. They make the translation window ignore itself during capture and hide its chrome until hover.

### Gaps
- I found no first-party documentation of Sugoi Translator/Sugoi Toolkit's overlay UX. Searches returned only unrelated tools.
- NVIDIA App overlay and OBS docs were not fetched. The OBS snapping details below come from a code-mirror commit summary.
- I could not verify LunaTranslator's text styles (outline, shadow, "bubble" rendering) because the docs site failed with SSL errors and DeepWiki returned HTTP 429.

---

## 2. Movement and placement patterns: drag, snap, anchor, remember, nudge, lock/unlock, reset

### Takeaway
No source quantifies "drag anywhere" against "drag handle" for overlays. The platform patterns that hold up best combine:
- direct manipulation (drag by the body or by any edge),
- magnetic snapping to edges and corners (KWin's default snap zone is **10 px**),
- a non-drag alternative for moving, which WCAG 2.5.7 requires,
- a separate "locked/click-through" state for play and "unlocked/editing" state for moving, with an easy way to switch between them,
- a one-click "restore default position".

### Cited Findings
- **WCAG 2.5.7 Dragging Movements (AA):** "All functionality that uses a dragging movement for operation can be achieved by a single pointer without dragging, unless dragging is essential." — [WCAG 2.2](https://www.w3.org/TR/WCAG22/)
- **WCAG 2.5.8 Target Size (Minimum, AA):** targets must be "at least 24 by 24 CSS pixels" unless they are spaced apart or another exception applies. **2.5.5 (Enhanced, AAA):** "at least 44 by 44 CSS pixels". — [WCAG 2.2](https://www.w3.org/TR/WCAG22/)
- **Fitts's law, per NN/g:** "Screen edges act as natural walls for the cursor", which makes them "infinite targets" where "there is no danger of overshooting". But "for touchscreens, it actually takes longer to hit targets placed around the edges." Labels make targets bigger, and crowded targets cause overshoot errors. — [NN/g: Fitts's Law](https://www.nngroup.com/articles/fitts-law/)
- **Snap thresholds:** KWin's "border snap zone" and "window snap zone" both default to **10 px** (max 100 px). Setting either to 0 turns snapping off. — [KDE KWin moving.ui (search summary)](https://lxr.kde.org/source/plasma/kwin/src/kcms/options/moving.ui)
- **OBS:** offers snapping to screen edges, to other sources and to the horizontal and vertical centre (centre snapping is off by default), plus a "Snap Sensitivity" setting. — [OBS commit mirror (search summary)](https://git.tjdev.de/mirror/obs-studio/commit/5911b265780c95c8f920fca235257fbe216ce6e2)
- **Corner snapping and edge stashing (PiP):** drag the window to any corner, or off the side to hide it. — [Apple Support PiP](https://support.apple.com/en-ph/guide/ipod-touch/iphcc3587b5d/ios)
- **Magnetic dismiss target** (Android bubbles). — [AOSP](https://android.googlesource.com/platform/packages/apps/Launcher3/+/eceb797d2f%5E%21/)
- **Restore default position** (macOS Live Captions). — [Apple Support](https://support.apple.com/guide/mac-help/use-live-captions-mchldd11f4fd/mac)
- **Lock/click-through discovery patterns:**
  - LunaTranslator reveals its toolbar on hover. In click-through mode it reveals it only when the mouse reaches "a specific area". — [LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
  - Torii shows its border only on hover. — [Torii](https://toriitranslate.com/visualnovel)
  - Discord uses a global lock hotkey (Shift+`). — [How-To Geek](https://www.howtogeek.com/663465/how-to-enable-and-customize-discords-in-game-overlay/)
  - Game Bar has a click-through toggle on each widget. — [ElevenForum](https://www.elevenforum.com/t/enable-or-disable-mouse-click-through-on-xbox-game-bar-pinned-widgets.14548/latest)
  - A Lemmy discussion of overlay apps describes windows opening in either "click-through" or "click mode", with click-through windows refocused from the tray icon. — [Lemmy thread (search summary)](https://lemmy.cleberg.net/post/3275/3354)
- **Anchoring to the source window:** LunaTranslator's "Bind to Window" underpins features such as following the game window and muting it. Its OCR guide covers "Binding Game Window in OCR Mode". — [LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md); [Binding Game Window in OCR Mode (title only, page did not load)](https://docs.lunatranslator.org/en/gooduse/gooduseocr.html)
- **Per-game persistence:** Steam's Notes are stored per game, and overlay defaults "stay the same between games". — [PCGamesN](https://www.pcgamesn.com/steam/in-game-overlay-update)
- **Auto-placement away from content (evidence from subtitles):**
  - Dynamic subtitle placement that puts subtitles just below the region of interest and near the speaker, using eye-tracking data, let viewers spend longer on both the ROI and the subtitles than conventional subtitles did. — [Akahori et al., VISIGRAPP 2017](https://www.scitepress.org/Papers/2017/62622)
  - Dynamic subtitles "can lead to improved user experience, although not for all types of subtitle users". — [Brown et al., "Dynamic Subtitles: the User Experience"](https://research.manchester.ac.uk/en/publications/dynamic-subtitles-the-user-experience/)
  - Game subtitles should move up when temporary UI (such as QTE prompts) occupies their space. — [Game Developer: How to do subtitles well](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)

### Inferences (recommendations)
- **Two clear states:**
  - **Reading (default):** click-through, no visible chrome, never takes focus.
  - **Arrange:** the box takes clicks and shows its border, grip, resize handles and a small toolbar.

  Users can enter Arrange in several ways, so that every input type has a route:
  1. Hover a small "grip" pill that fades in at the box's top edge. This pill is the only part of the window that takes clicks while in Reading mode.
  2. Hold a modifier (default: Alt, or Option on macOS) while the pointer is over the box. The whole box then becomes draggable. This follows the hold-modifier convention from Yomitan and Discord.
  3. A global hotkey, which can be rebound.
  4. A tray or menu-bar item.
  5. A gamepad chord or the QAM button on Deck.

  Leave Arrange automatically after a few seconds without interaction, on Esc, or on clicking outside the box.
- **Drag anywhere in Arrange; drag only by the handle in Reading.** In Arrange the whole box is the drag target, which suits Fitts's law because it is the biggest possible target. In Reading only the grip pill is a target, so ordinary clicks fall through to the game. Make the grip at least **24×24 px** (WCAG AA), and **≥44×44 px** on touch (Steam Deck, tablets).
- **Snapping:**
  - Use magnetic snap zones of about **10 px at 100% scale**, following the KWin default and scaled by DPI. Snap to: screen edges and corners, the screen's horizontal centreline (the classic subtitle position), the edges of the **detected dialogue box or captured region**, and the edges of the game window.
  - Show snap guides while dragging.
  - Holding Shift or Ctrl turns snapping off temporarily. This is a design-tool convention and is my opinion, not drawn from the sources.
- **Anchor modes**, offered as one simple choice: "Stay where I put it" (absolute screen position) / "Follow the game window" (position relative to the window) / "Cover the source text" (exactly over the capture region, used by replace-in-place). Remember the choice and the geometry **per game or app** (keyed by executable or window class) and per monitor setup.
- **Non-drag alternatives** (required by WCAG 2.5.7):
  - A "Position" popover with a 3×3 grid of placements (corners, edges, centre) plus "Over source text".
  - Arrow-key nudge while in Arrange: 1 px, or 10 px with Shift.
  - D-pad nudge on gamepad.
- **Reset:** "Restore default position" in the tray menu, the settings page and the gamepad menu. Also support undo of the last move (Ctrl/Cmd+Z while in Arrange). Users who drag the box off-screen, or onto a monitor that is later unplugged, need a guaranteed recovery path. Clamp the box to visible bounds whenever the display layout changes.
- **Auto-avoid** (optional, off by default for VNs): in subtitle-bar mode, if the bar would overlap the capture region, move to the opposite half of the screen. This applies the Netflix and BBC "move to top when bottom is occupied" convention.
- **Auto-hide when idle**, as macOS Live Captions does: fade the box out after N seconds with no new text, and offer "Keep on screen".

### Gaps
- I found no empirical study comparing drag-handle and drag-anywhere designs, or comparing snapping thresholds, for floating overlays specifically. The 10 px figure is a platform default, not a research result.
- I could not fetch Apple HIG panel/PiP guidance or Microsoft Fluent floating-window guidance (Apple HIG pages render with JavaScript).

---

## 3. Overlay modes: replace-in-place vs side-by-side vs subtitle bar vs hover/tooltip vs history. When to use each?

### Takeaway
Each mode has a precedent:
- **Replace-in-place**: Google Lens AR Translate, Torii's image overlay, manga inpainting tools, Decky Translator.
- **Floating box over the dialogue box**: Torii's text overlay, Translumo, LunaTranslator.
- **Docked or floating caption bar**: Windows and macOS Live Captions.
- **Hover/lookup**: Yomitan, YomiNinja.
- **History/backlog**: LunaTranslator's history window and the request for wheel-scroll history.

The best mode depends on content type, and on whether the user is reading for immersion or learning.

### Cited Findings
- **In-place with style matching:** Google moved from "color blocks" to erasing the original text with Magic Eraser so "translated text will match the original style", at about 100 ms per frame. — [9to5Google](https://9to5google.com/2022/12/05/google-lens-translate-camera/)
- Torii's "image overlay" inpaints the translation "into the game's artwork, with no box around it". Its "text overlay" uses a floating window and works in both hook and OCR modes. — [Torii](https://toriitranslate.com/visualnovel)
- Manga translator products in 2026 advertise AI inpainting that removes the source text from speech bubbles and redraws translated text in the original position and style. Examples include "Seamless Overlay Mode" (Manga Web Translator) and a 1.5 s overlay time (MangaX). — [OpenL blog: Best Manga Translator 2026](https://blog.openl.io/best-manga-translator-2026); [App Store: Manga Web Translator](https://apps.apple.com/us/app/-/id6755601184) (vendor and marketing claims)
- **Decky Translator** (Steam Deck): hold L4 for a "Quick Translation" overlay and hold again to turn it off. It captures the screen, runs OCR, translates and draws an overlay. Options include font scaling and OpenDyslexic. A 2025–26 update made "overlay text … redistribute itself more cleanly to fit". — [Decky-Translator GitHub](https://github.com/cat-in-a-box/Decky-Translator); [SteamDeckHQ](https://steamdeckhq.com/news/decky-translator-plugin-offline-translations/)
- **Live Captions docked mode** reserves screen space, so it never covers content. Floating mode covers content and must be moved by the user. — [Microsoft Support](https://support.microsoft.com/accessibility/windows/use-live-captions-to-better-understand-audio)
- **Hover lookup:** Yomitan scans while a modifier key is held. — [Yomichan welcome](https://git.foosoft.net/alex/yomichan/raw/branch/master/ext/welcome.html)
- **WCAG 1.4.13 Content on Hover or Focus:** extra content must be **Dismissible** without moving the pointer, **Hoverable** (the pointer can move onto it without it vanishing) and **Persistent** (it stays until the trigger is removed or the user dismisses it). — [WCAG 2.2](https://www.w3.org/TR/WCAG22/)
- **History in place:** a user wants mouse-wheel history in the main window rather than a separate panel, because a panel "break[s] the reading flow". — [LunaTranslator #2233](https://github.com/HIllya51/LunaTranslator/issues/2233)
- **Netflix:** subtitles are "center justified and placed at either the top or bottom of the screen". Japanese may also be vertical. — [Netflix Timed Text Style Guide: General Requirements](https://partnerhelp.netflixstudios.com/hc/en-us/articles/215758617-Timed-Text-Style-Guide-General-Requirements)

### Inferences (recommended mode list and when to use each)
1. **Cover / Replace in place ("Overlay on dialogue box")**: the default for VNs and for games with a fixed text box.
   - The box snaps exactly to the capture region.
   - Its background is sampled from the region's border pixels (median colour), or the box uses a blur or frosted backdrop. An optional inpaint mode is available for advanced users.
   - Text auto-fits by binary-searching the font size between a minimum (accessibility floor, see §4) and a maximum, wrapping to the box width. If the text still overflows at the minimum size, grow the box downward or show a "more" scroll affordance. Never shrink below the readable floor.
   - Only works well when the capture region is stable. The overlay must be excluded from capture (as Translumo does), or OCR will read our own text.
2. **Subtitle bar (docked or floating)**: for games with changing text positions, video, and general screen text.
   - Centred at the bottom by default, with a top or bottom toggle (Netflix/BBC convention).
   - Optional "dock" mode reserves screen space where the OS allows it, like Live Captions.
3. **Side panel / companion window ("Reader")**: for learners and e-books. A larger window with original plus translation, furigana or romanization, word lookup and scrollable history. Lives on a second monitor or beside a windowed game.
4. **Hover / point-to-translate (Lookup)**: for game UI, menus, manga panels and dense pages, where translating everything would cover too much.
   - Hold a modifier, or a gamepad trigger, and point. A tooltip appears next to the pointed text, never on top of it.
   - Must meet WCAG 1.4.13: Esc dismisses, the tooltip is hoverable, and it persists.
5. **Snapshot / on-demand full-screen translate**: for manga pages, menus and static screens. One button press translates everything visible in place, as Decky Translator's L4 hold and Google Lens do. The same button dismisses it.
6. **History / backlog**: always available. Scroll the wheel (or a D-pad direction) over the overlay to step back through lines in place, and auto-return to live text when a new line arrives (per the LunaTranslator request). A full backlog panel opens from the toolbar.

Rule of thumb (my opinion): fixed dialogue box → Cover. Text appears in varying places → Subtitle bar or Snapshot. Learning → Reader plus Lookup. Static pages (manga, e-reader screenshots) → Snapshot in place.

### Gaps
- I found no published user study comparing replace-in-place with side-by-side for comprehension or immersion.
- I found no source on auto-fit typography algorithms used by existing translators. Decky Translator's "redistribution" is mentioned but not specified.

---

## 4. Readability on arbitrary game backgrounds and accessibility guidelines (numbers)

### Takeaway
Every authoritative source converges on the same few rules:
- a **solid or semi-opaque backplate**, ideally combined with an outline;
- sans-serif, mixed-case text;
- **≤40–42 characters per line and ≤2 lines** for subtitles;
- large default sizes (**46 px at 1080p** recommended for subtitles; **18 px PC / 26 px console** at 1080p as the absolute floor for any text);
- text scalable to **200%**;
- backplate opacity adjustable from **0–100%**, with **about 50%** as a sensible default;
- WCAG contrast of **4.5:1**, or **3:1** for large text;
- a live preview of style settings.

### Cited Findings
**Xbox Accessibility Guidelines (XAG 104 Subtitles & Captions, updated June 2026):**
- Avoid lines longer than **40 characters**. Show **no more than two lines** (three in exceptional cases). Use mixed case, offer at least one sans-serif option, and avoid fonts with tight spacing. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- "Players should be able to place a solid background behind subtitle and caption text… The color of this background should be configurable". "Players should be able to adjust the opacity of the background on a scale from 0 to 100 percent." — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- Text must scale to a minimum of **200%** of the default minimum size. Subtitles should use larger defaults than menu text because they are on screen briefly. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- Show the speaker's name when the speaker changes, or after a pause of more than 1–2 minutes. Colour may identify speakers but only together with text. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- "Provide a visual simulation of what subtitle and caption presentation options will look like", ideally "in a realistic game context". Example: Forza Horizon 4 lets players preview the subtitle with an opacity slider. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- Games should inherit platform-level caption settings by default. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)

**XAG 101 Text display:**
- Minimum text height: **Console 26 px at 1080p (52 px at 4K)**, **PC/VR 18 px at 1080p (36 px at 4K)**, **Mobile 18 px at 100 DPI / 36 px at 200 DPI / 72 px at 400 DPI**. Size is measured as body height (ascender to descender). "Platform-provided screen magnification tools aren't an appropriate mitigation for small text size." — [XAG 101](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/101)
- For text blocks longer than two lines: line width ≤ **80 characters (40 for CJK)**, line spacing ≥ **1.5**, paragraph spacing ≥ **2×** line spacing, letter spacing ≥ **0.12×** font size, word spacing ≥ **0.16×** font size. Text should be left- or right-aligned according to language, not centred or justified. — [XAG 101](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/101)
- Fenyx example: white text with a black outline for "visibility, regardless of the color of elements behind the text". — [XAG 101](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/101)

**Game Accessibility Guidelines:**
- "Text is presented no smaller than **46px@1080p**". "Text is against a solid or semi-opaque background (known as letterboxing), ideally combined with an outline/shadow too". "No more than **40 characters per line**, and two lines per subtitle". — [GAG: present subtitles in a clear, easy to read way](https://gameaccessibilityguidelines.com/if-any-subtitles-captions-are-used-present-them-in-a-clear-easy-to-read-way/)

**Ian Hamilton, "How to do subtitles well" (Game Developer):**
- Channel 4 requires HD subtitles at **46 px** (26 px SD). Amazon's UI minimum is **28 px at 1080p**. Broadcast line length is **37–40 characters**. — [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)
- Letterbox at **50% opacity** as the default. A drop shadow alone is not enough; use a prominent black stroke. — [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)
- A single-word subtitle needs at least 1 s on screen. A typical line needs about 2–2.5 s. Leave about ¼ s between subtitles. — [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)
- Avoid mid-red for speaker colours because colour-blind viewers see it as brown. A cited CNet survey found 79% of gamers use subtitles (the author calls it "unscientific"). — [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)

**Netflix:**
- English: **42 characters per line**; reading speed up to **20 cps** for adults and **17 cps** for children. — [Netflix English (USA) Timed Text Style Guide](https://partnerhelp.netflixstudios.com/hc/en-us/articles/217350977-English-USA-Timed-Text-Style-Guide)
- Each subtitle event lasts at least **5/6 s** and at most **7 s**, over at most **2 lines**. Break lines after punctuation and before conjunctions or prepositions. Never split an article from its noun or a first name from a last name. — [Netflix General Requirements](https://partnerhelp.netflixstudios.com/hc/en-us/articles/215758617-Timed-Text-Style-Guide-General-Requirements)

**BBC** (primary page blocked; secondary sources):
- Reading speed **160–180 words per minute**. Line length was 37 characters for teletext and is **68% of the width of a 16:9 frame** for online video. — [Clevercast summary of BBC guidelines](https://clevercast.com/bbc-subtitling-guidelines)

**WCAG 2.2:**
- **1.4.3:** contrast ≥ **4.5:1**, or **3:1** for large text (≥18 pt, or 14 pt bold, or the CJK equivalent).
- **1.4.6 (AAA):** **7:1**, or 4.5:1 for large text.
- **1.4.11:** UI components and graphics ≥ **3:1**.
- **1.4.4:** resize text to **200%**.
- **1.4.12:** text spacing of 1.5, 2, 0.12 and 0.16.
- **2.3.3:** motion animation triggered by interaction can be disabled.

— [WCAG 2.2](https://www.w3.org/TR/WCAG22/)

**Backplate vs outline vs shadow:**
- Search-engine summaries rank background box > outline > drop shadow, citing W3C and broadcast discussion. They also say drop shadows "increase the sense of 'busyness'" and that "In general it is preferable not to use drop shadows for the purpose of improving text legibility". — [Blitzcut blog (vendor, secondary)](https://blitzcutai.com/blog/caption-background-vs-outline-vs-shadow); [W3C public-pfwg-comments thread, BBC's Nigel Megitt (search summary, not fetched)](https://lists.w3.org/Archives/Public/public-pfwg-comments/2014OctDec/0003.html)

**Dyslexia:**
- The British Dyslexia Association style guide (via secondary copies) recommends:
  - 12–14 pt;
  - larger letter spacing (about 35% of the average letter width);
  - word spacing ≥ 3.5× letter spacing;
  - line spacing 1.5;
  - dark text on a light, **not white**, background, such as cream or pastel;
  - no italics.

  — [Ako Aotearoa Dyslexia-Friendly Style Guide PDF (search summary)](https://ako.ac.nz/assets/Knowledge-centre/ALNACC-Resources/Dyslexia-resources/230907-Dyslexia-Friendly-Style-Guide.pdf); [Dyslexia Scotland formats PDF](https://dyslexiascotland.org.uk/wp-content/uploads/2023/09/DyslexiaFriendlyFormats-2.pdf)
- Decky Translator ships an OpenDyslexic font option. — [Decky-Translator GitHub](https://github.com/cat-in-a-box/Decky-Translator)

**Handheld:**
- Steam Deck Verified requires all in-game fonts to be at least **9 px tall at 1280×800**. — [Blendo Games: Planning for Steam Deck Verification (search summary, not fetched)](https://blendogames.com/news/post/2026-02-19-steamdeckverification/)

### Inferences (recommended defaults)
**Default style:** the "Clear" preset.
- White text with a 2–3 px dark outline, on a near-black backplate at 50–60% opacity with 8–12 px corner radius and padding of about 0.5–0.75 em.
- Backplate opacity slider from 0–100%. At 0%, warn if the estimated contrast against the sampled background falls below 4.5:1.

**Adaptive contrast:**
- Sample the background behind the box: the capture region for Cover mode, or the screen pixels for the bar.
- Compute the WCAG contrast ratio and raise backplate opacity automatically until it reaches ≥4.5:1, or ≥3:1 for large text.
- Expose this as a single "Auto contrast" toggle (on by default).

**Blur/frosted backdrop:**
- Use it as a style option, not as a substitute for contrast. Blur lowers the backdrop's detail but not its luminance, so pair it with a tint.
- macOS Live Captions and Windows Live Captions both use solid configurable backgrounds.

**Default sizes:**
- Subtitle bar: about **46 px at 1080p**, scaled by output height (about 34 px at 800p on Deck).
- Hard floor: about **26 px at 1080p**, or 18 px for PC monitors close to the viewer.
- The setting scales up to **≥200%**.
- In Cover mode, auto-fit never goes below the floor; the box grows instead.

**Line length and lines:**
- Bar mode: ≤42 Latin characters per line, ≤2 lines. Use editorial line breaks (Netflix rules) when the translation engine allows.
- Cover mode follows the VN box geometry. 3–4 lines are fine because VN reading is self-paced; that is opinion.
- CJK target: ≤40 glyphs per line for blocks (XAG 101).

**Fonts:**
- Ship one high-legibility sans font with full CJK, Cyrillic and other coverage (for example, a Noto Sans family).
- Offer an optional dyslexia-friendly font, letter/word/line spacing sliders, and a "cream background / dark text" theme.
- Do not claim dyslexia fonts are evidence-based (see Gaps).

**Speaker names:**
- Show "Name:" on speaker change, when OCR or the hook provides it. Colour coding is optional and always paired with the text label.

**Preview:**
- Every style control shows a live preview over a real screenshot of the user's game. Grab the capture region's last frame. This follows XAG 104 and Forza.

**Accessibility minimums for the overlay's own UI:**
- Grip, buttons and handles ≥24×24 px (≥44×44 on touch).
- Chrome contrast ≥3:1.
- Everything reachable by keyboard and gamepad.
- Honour OS "reduce motion" and "reduce transparency".
- Never auto-scroll or blink without a pause control (WCAG 2.2.2, for content lasting more than 5 s).

### Gaps
- I could not fetch the BBC subtitle guidelines directly (blocked). The figures above come from a secondary summary.
- I found no rigorous primary study, in this session, comparing outline, shadow, box and blur on game backgrounds. The ranking comes from secondary and vendor sources.
- The evidence that dyslexia fonts such as OpenDyslexic help is generally reported as weak, but I could not retrieve primary studies in this session. Treat the font as a preference option, not an accessibility fix.
- I found no guidance on the minimum size of furigana or ruby text.

---

## 5. Original + translation, furigana/romanization, streaming/partial text, transitions, "translating…" state, errors

### Takeaway
The strongest evidence is Google's CHI 2023 live-caption study. **Users prefer stability over accuracy for text already shown.** Append new tokens, only change earlier text when the line layout is preserved, and use smooth fades and scrolls. Animations should be short: about **100 ms** for feedback, **200–300 ms** for larger changes, never **≥500 ms**. Showing the original text is a user toggle, not the default (LunaTranslator's "Show/Hide Original Text").

### Cited Findings
- **Google "Modeling and improving text stability in live captions" (CHI EA 2023):**
  - Interim updates cause "flicker" that impairs reading through "distraction, fatigue, and difficulty following the conversation".
  - The fix combines tokenized alignment, semantic merging and smooth animation. Additions at the end are appended. Mid-sequence changes are applied **"only if the updates do not break an existing line layout"**. Re-captioning happens only when the new text is semantically different (similarity < 0.85).
  - "Users preferred stability over accuracy for previously displayed captions."
  - In a study with **123 participants**, stabilized captions were rated better on comfort, readability, distraction, fatigue and overall experience (p < 0.01).

  — [Google Research blog](https://research.google/blog/modeling-and-improving-text-stability-in-live-captions/); [paper PDF](https://ruofeidu.com/papers/Liu_ModelingAndImprovingTextStabilityInLiveCaptions_CHIEA2023.pdf)
- **NN/g animation timing:**
  - Simple feedback should take about **100 ms**. Substantial changes such as modals should take **200–300 ms**.
  - "In most cases, a range of 100–400 ms is appropriate, with 400ms being a very slow animation". "At 500ms, animations start to feel like a real drag".
  - Entrances can be slightly longer than exits (for example, 300 ms in and 200–250 ms out). Prefer ease-out. "The more frequent the animation, the more subtle and shorter".

  — [NN/g: Executing UX Animations: Duration and Motion Characteristics](https://www.nngroup.com/articles/animation-duration/)
- **WCAG 2.2:**
  - 2.3.3: interaction-triggered motion must be possible to disable.
  - 2.2.2: moving or scrolling content that lasts more than 5 s needs pause/stop/hide.

  — [WCAG 2.2](https://www.w3.org/TR/WCAG22/)
- LunaTranslator has separate toggles for "Show/Hide Original Text" and "Show/Hide Translation" (the master switch), plus Read Aloud, Selectable text and Look Up Word. Its README lists furigana and learning features. — [LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- macOS Live Captions hides itself when there is no audio. — [Apple Support](https://support.apple.com/guide/mac-help/use-live-captions-mchldd11f4fd/mac)
- **Subtitle timing:** at least 5/6 s per event (Netflix) and at least 1 s for a single word (Hamilton). — [Netflix](https://partnerhelp.netflixstudios.com/hc/en-us/articles/215758617-Timed-Text-Style-Guide-General-Requirements); [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices)

### Inferences (recommendations)
**Text change transition:**
- When a new VN line arrives, keep the box geometry fixed and crossfade the text over about **120–180 ms** (fast in, ease-out).
- With Reduce Motion on, swap instantly.
- Never let the box resize or jump on every line; resize only when needed, and only upward.

**Streaming LLM output:**
- Hold the old line until the first chunk of the new translation is ready, so there is never an empty flash.
- After that, **append tokens only**, with a soft fade-in per token of about 100 ms.
- Do not reflow earlier text. If a later pass revises the start of the line, apply the change only at the end or only if it keeps the line layout (Google's rule).
- Offer "Show complete sentences only" for users who dislike streaming.

**"Translating…" state:**
- No spinner over the text.
- Show a 2–3 px progress shimmer or pulsing dot on the box edge, or dim the previous line to about 60% opacity, but only if latency exceeds about 300–500 ms. Below that, show nothing.

**Original + translation layouts:**
- Translation only: the default for immersion.
- Translation over a smaller, dimmed original: the learner preset.
- Original with furigana or romanization and translation on hover or press: the advanced learner preset.

Keep the original visually secondary (about 70% size, lower contrast, but still ≥4.5:1). Make the layout a per-profile setting.

**Error states:**
- Show a small, non-blocking badge in the overlay chrome (for example, "Offline – using local model", "API key invalid – fix", "No text found in region") and a one-tap fix action.
- Never use a modal dialog in front of the game.
- Never replace the last good translation with an error message. Keep it visible and dimmed, with the badge.
- If OCR finds nothing, keep the previous line and do not flash an empty box.

**Idle:** optionally fade the box to the "click-through opacity" after N seconds without new text, following the macOS Live Captions auto-hide and Game Bar's separate opacities.

### Gaps
- I found no research on whether learners benefit more from bilingual, translation-only or hover-original layouts in games or VNs.
- I found no UX guidance specific to LLM token-streaming translation, beyond the ASR caption stability research.

---

## 6. Region selection UX

### Takeaway
Tools use three patterns: drag a rectangle with a hotkey (Translumo Alt+Q, LunaTranslator "Select OCR Region"), auto-detect the window or control under the cursor (ShareX), and bind to a window so the region follows it (LunaTranslator). Good tools also offer "re-OCR the same region", visible region borders that can be toggled off, and multiple regions.

### Cited Findings
- Translumo: Alt+Q selects the capture area. "Reducing the capture area decreases the chance of picking up random letters from the background", and larger frames take longer to process. — [Translumo README](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md); [choge-blog](https://www.choge-blog.com/hobby/translumo/)
- LunaTranslator offers:
  - "Select OCR Region", to designate or modify recognition areas;
  - "Show/Hide Region Border", to display ranges or clear all selected ranges, which implies several ranges are possible;
  - "Perform OCR Again … at the original location without having to re-select";
  - "Bind to Window".

  — [LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- ShareX "Region (Windows & controls)": when the user hovers over a window or UI element, "it will automatically select the rectangular area so you don't need to drag". — [ShareX (search summary)](https://github.com/banksymate/ShareX)
- Torii: place the OCR window over the dialogue box. Its border appears only on hover. — [Torii](https://toriitranslate.com/visualnovel)
- macOS: Apple recommends `SCContentSharingPicker`, the system picker, for letting people choose content. — [Apple: SCContentSharingPicker](https://developer.apple.com/documentation/screencapturekit/sccontentsharingpicker)
- Wayland: the portal shows its own dialog for picking a monitor or window. Apps can request `persist_mode` and get a `restore_token`, so later sessions restore the selection without the dialog. If restoring fails, the dialog appears again. — [Georges Stavracas, "Adventures with portals"](https://feaneron.com/2021/11/13/adventures-with-portals/)

### Inferences (recommendations)
**Region picker flow** (one hotkey, gamepad action or toolbar button):
1. The screen dims and the window or element under the cursor highlights (ShareX-style). Click to accept it, or drag a rectangle.
2. Show a magnifier loupe and pixel dimensions while dragging. Snap to auto-detected text-block or dialogue-box edges, found from a quick OCR or edge-detection pass, using about 10 px magnetism.
3. Show an "Auto-detect dialogue box" button. It runs text detection on a few frames, proposes the most stable text-dense rectangle, and the user confirms with one click.
4. Confirm with Enter or (A), cancel with Esc or (B).

**After selection:**
- The region shows as a thin dashed outline only while in Arrange mode or while hovered; it is invisible in Reading mode.
- The region can be resized with the same handles.
- "Re-pick" is one click.

**Multiple regions:** named regions (for example, "Dialogue", "Choices", "Name box"), each with its own output mode. For example, the dialogue uses Cover, while menu choices use Lookup or Snapshot.

**Store regions relative to the game window**, not absolute screen coordinates, so they survive the window moving or resizing. LunaTranslator's binding shows the value of this.

**The overlay must be excluded from capture.** Use the platform's exclusion APIs where possible; otherwise hide the overlay during capture.

### Gaps
- I found no published UX evaluation of auto-detecting VN dialogue boxes, and no existing tool documenting such a feature, beyond OCR-region heuristics.
- I could not fetch the Windows Snipping Tool or macOS screenshot window-pick documentation.

---

## 7. Onboarding and permissions UX; first run under a minute; presets

### Takeaway
NN/g evidence shows that up-front tutorials do not improve task success and make tasks feel harder. Onboarding should be a short "do it" flow, not a tour.

Permissions are the biggest friction:
- **macOS Sequoia** re-prompts screen capture **monthly** for apps that bypass the system picker. `SCContentSharingPicker` is Apple's recommended alternative.
- **Wayland** requires a portal dialog, but `restore_token` can make it a one-time step.

### Cited Findings
- **NN/g mobile tutorials** (quantitative test with 70 users and 4 apps):
  - Task success was 91% with tutorials versus 94% when they were skipped (no significant difference).
  - Time was 93.5 s versus 85.2 s (not significant).
  - Tutorial readers rated tasks **harder** (4.92 vs 5.49 ease).
  - NN/g recommends contextual help instead.

  — [NN/g: Mobile-App Onboarding / tutorials](https://www.nngroup.com/articles/mobile-tutorials/)
- **macOS Sequoia** shows a periodic prompt: "[App] is requesting to bypass the system private window picker and directly access your screen and audio". The choices are "Allow For One Month" or Open System Settings. The interval changed from weekly to monthly during the beta. — [9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/); [Macworld](https://www.macworld.com/article/2429205/macos-sequoia-requires-regular-permission-checks-when-using-certain-apps.html); [Apple Developer Forums thread](https://developer.apple.com/forums/thread/765103)
- Apple recommends `SCContentSharingPicker`, the system screen-sharing control, for selecting content and managing streams. — [Apple docs](https://developer.apple.com/documentation/screencapturekit/sccontentsharingpicker); [WWDC23 "What's new in ScreenCaptureKit"](https://developer.apple.com/videos/play/wwdc2023/10136/)
- **Wayland portal:** `persist_mode` plus `restore_token` restores the previous selection, and the dialog appears again only if restoring fails. — [feaneron.com](https://feaneron.com/2021/11/13/adventures-with-portals/)
- **XAG 104:** subtitles should be on by default, or configurable before content starts. Offer a live preview of settings. Inherit platform caption settings. — [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- **Torii:** "detects the game's language on its own. You just pick the one you want to read in." — [Torii](https://toriitranslate.com/visualnovel)
- **LunaTranslator** is powerful but its setup is reported as complex. The advice given is to "start with a simple workflow and add better engines when you confirm text is being captured". — [airmore.ai (secondary)](https://airmore.ai/ai-game-translation-tools.html)
- **Translumo setup:** choose languages → choose OCR engines → select capture area → run. — [choge-blog](https://www.choge-blog.com/hobby/translumo/)

### Inferences (recommended first-run flow, target under 60 s)
1. **Language** (about 5 s): "I want to read in: [OS language preselected]". The source language is auto-detected.
2. **What are you reading?** (about 3 s): big cards for Visual novel / Game / Manga & comics / Books & web / Anything on screen. Each sets a preset (see below), and all of them can be changed later.
3. **Permission** (about 10–20 s), shown only when needed, with a one-sentence reason and a screenshot of the exact OS dialog the user is about to see.
   - macOS: use the system content picker first, to avoid the monthly bypass prompt. Fall back to Screen Recording permission, and if a restart is required, say so clearly before it happens.
   - Wayland: one portal dialog with "remember". Store the restore token.
   - Windows: no prompt.
4. **Pick what to translate** (about 10–15 s): "Click the game window" (window highlight under the cursor). Then: "Drag a box around where the text appears, or press Auto-detect".
5. **First translation appears** in Cover mode over the chosen region within a few seconds. A single coach-mark points at the grip: "Hover here (or hold Alt) to move me. Press [hotkey] to hide." It dismisses itself after the first move. This is contextual help rather than a tour, as NN/g recommends.
6. **Done.** Settings stay hidden behind one gear icon. Engine and API-key setup happens only if the user leaves the free or offline default.

**Presets** (each is a bundle of mode, style, capture cadence and region type):

| Preset | Default mode | Capture | Style |
|---|---|---|---|
| Visual novel | Cover over dialogue box | Auto, on text change | Matched or sampled backplate; history wheel on |
| Game (action/RPG UI) | Subtitle bar + Lookup | Auto with region; on-demand Snapshot | High-contrast box, top/bottom auto-avoid |
| Manga & comics | Snapshot in place (bubble-by-bubble) | On demand (page turn) | Sampled bubble fill / inpaint |
| Books & web / e-reader | Reader side panel or Lookup | On demand or on page turn | Larger text, original+translation |
| Learning | Reader + furigana + hover lookup | Auto | Bilingual |

**Settings that matter** (top level, about 8 items). Everything else goes behind "Advanced":
- target language;
- mode;
- text size;
- background opacity (0–100%);
- font (Clear / Dyslexia-friendly / Match game);
- show original (off / below / hover);
- hotkeys or gamepad chord;
- translation engine (Local / Online / API key).

Per-game profiles store region, mode, position and style automatically.

### Gaps
- I could not verify whether macOS 26 (Tahoe) changed the monthly screen-capture prompt; the search budget ran out. Re-check this.
- I found no data on drop-off rates in first-run flows for comparable tools.
- I did not research the behaviour of GNOME, KDE and wlroots portal implementations on handhelds (Bazzite, SteamOS desktop mode).

---

## 8. Gamepad / handheld (Steam Deck, gamescope) UX

### Takeaway
On Steam Deck Game Mode, the best-known prior art (Decky Translator) lives in the **Quick Access Menu (QAM)** through Decky Loader. A held back button (**L4**) toggles a full-screen in-place translation overlay; holding it again dismisses it, or the user dismisses it from the QAM. Font scaling and a dyslexia font are its main options. Steam's own chord convention is to hold the Steam button and press another button, and holding Steam lists the shortcuts. Touch dragging must use larger targets than mouse UI, and screen edges are slower to hit on touch.

### Cited Findings
- **Decky Translator:**
  - "Hold L4 button for a Quick Translation" and hold again to disable. Close the overlay from the QAM. Button combinations are configurable in a Controls tab.
  - Options include Font Scaling and OpenDyslexic.
  - Known limitations: occasional black-screen captures, scaling problems on non-default SteamOS setups, and no desktop mode support.

  — [Decky-Translator GitHub](https://github.com/cat-in-a-box/Decky-Translator)
- Decky Translator added offline translation (packages of about 1.4 GB) and local Chromium Screen-AI OCR as the default. "Handhelds other than the Steam Deck should not work". — [SteamDeckHQ](https://steamdeckhq.com/news/decky-translator-plugin-offline-translations/)
- Decky Loader injects community plugins into Game Mode, where they appear in the QAM. — [SteamDeckHQ](https://steamdeckhq.com/news/decky-loader-plugin-translate-on-screen/)
- **Steam Deck chords:** holding the Steam button for about a second shows the shortcut list. Examples are Steam+X (keyboard), Steam+R1 (screenshot), Steam+L1 (magnifier) and Steam+B (force quit). — [Gizmodo](https://gizmodo.com/steam-deck-tips-1851434800/3); [gamingdeputy guide](https://www.gamingdeputy.com/all-keyboard-shortcuts-for-steam-deck-ultimate-guide/)
- **Steam Deck Verified** requires fonts ≥9 px at 1280×800. — [Blendo Games (search summary)](https://blendogames.com/news/post/2026-02-19-steamdeckverification/)
- On touchscreens, targets at screen edges take longer to hit. — [NN/g Fitts's law](https://www.nngroup.com/articles/fitts-law/)
- **Gamescope:** third-party tools that open their own windows have known compatibility problems. Community projects such as "gamescope-overlay-injector" exist to work around overlay injection. — [SteamTinkerLaunch wiki: GameScope (search summary)](https://github.com/sonic2kk/steamtinkerlaunch/wiki/GameScope)
- **XAG 101 mobile scaling:** 18 px at 100 DPI, 36 px at 200 DPI. The Deck's 7" 1280×800 panel works out to about 216 PPI, which is my own arithmetic. — [XAG 101](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/101)

### Inferences (recommendations)
**Gamepad action map.** Defaults should avoid Steam's reserved chords and should be rebindable through Steam Input.
- **Toggle overlay:** hold a back button (L4 or R4), matching Decky Translator.
- **Translate now (Snapshot):** short-press a back button.
- **Arrange mode:** hold a back button plus a D-pad press. In Arrange:
  - the D-pad nudges the box (hold for acceleration);
  - the left stick moves it freely;
  - the right stick resizes it;
  - the bumpers cycle preset positions (bottom, top, over dialogue, corners);
  - (A) confirms and (B) cancels or reverts;
  - (Y) restores the default position.
- **History:** while the overlay is visible, the right trackpad or the D-pad up/down steps through earlier lines.

**QAM panel** (Decky plugin or the equivalent): about 6 big controls: On/Off, Mode, Text size, Background opacity, Position preset picker (a 3×3 grid as large tiles), Re-select region. Make them ≥44 px tall (touch) and fully D-pad navigable.

**Touch:**
- Long-press (about 400–500 ms) the box to enter Arrange, as Android bubbles do. Then drag, pinch-resize, and tap outside to exit.
- Snap targets at corners and edges must be magnetic, because touch is weak at edges.

**Font on Deck:** default about 32–36 px (the 46@1080p subtitle recommendation scaled to 800p). Floor of about 22 px for Cover mode. This is far above the 9 px Verified floor, which is meant for UI labels, not reading text.

**Gamescope:** plan for the overlay being drawn by a Steam/Decky-integrated surface or an external overlay mechanism, not as an ordinary X11 window. Implementation feasibility is outside the scope of these notes.

### Gaps
- I did not obtain official Valve documentation for QAM plugin UI conventions or the Steam Input chord API.
- I did not verify, from primary sources, how gamescope composites third-party overlay windows (for example, the `GAMESCOPE_EXTERNAL_OVERLAY` atom); searches did not surface it.
- I found no Reddit r/SteamDeck user feedback on Decky Translator's overlay UX; the search budget ran out.

---

## 9. Anti-patterns and user complaints from existing tools

### Takeaway
The recurring failures are:
- **focus stealing** from fullscreen games, which can minimize them;
- **overlays that block clicks** or cover the text being captured, including OCR reading its own output;
- **exclusive-fullscreen incompatibility**;
- **flicker** from re-rendering partial or updated text;
- **too many options up front** (LunaTranslator's 39 toolbar buttons and complex setup);
- **modal interruptions** such as the macOS monthly permission prompts.

### Cited Findings
- **Focus stealing:** newly spawned windows steal focus from fullscreen Wayland games on GNOME. A UI process (Sophos) stealing focus makes games minimize to the taskbar. Steam's own Friends UI windows steal focus when first created. — [GNOME Shell issue #2553](https://gitlab.gnome.org/GNOME/gnome-shell/-/issues/2553); [Sophos community](https://community.sophos.com/on-premise-endpoint/f/sophos-endpoint-software/94982/sophos-ui-exe-steals-focus-of-fullscreen-games/344457); [FixedSteamFriendsUI issue #10](https://github.com/TiberiumFusion/FixedSteamFriendsUI/issues/10)
- **Platform tools for not stealing focus:**
  - Win32 `WS_EX_NOACTIVATE`: "does not become the foreground window when the user clicks it". `WS_EX_TOOLWINDOW` keeps the window out of the taskbar and Alt+Tab. `WS_EX_TOPMOST` keeps it above non-topmost windows.
  - macOS: an `NSPanel` with `.nonactivatingPanel` lets "clicking the panel … not bring your app to the front".

  — [Microsoft Learn: Extended Window Styles](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles); [fazm.ai NSPanel patterns (secondary)](https://fazm.ai/blog/swiftui-floating-panel); [Apple: NSPanel isFloatingPanel](https://developer.apple.com/documentation/appkit/nspanel/isfloatingpanel)
- **Click blocking:** Game Bar explains click-through exists because "real-time strategy games often require the user to interact with all parts of the game, and thus having a pinned widget intercept a click is detrimental". — [ElevenForum](https://www.elevenforum.com/t/adjust-transparency-of-xbox-game-bar-pinned-widgets-in-windows-11.14550)
- **Exclusive fullscreen:** Translumo requires borderless or windowed mode. — [Translumo README](https://cdn.jsdelivr.net/gh/ramjke/translumo@master/README.md)
- **Self-capture:** Translumo's "Do not capture translation window" setting exists so the overlay can sit on the source without being OCR'd. — [choge-blog](https://www.choge-blog.com/hobby/translumo/)
- **Flicker:** live-caption instability causes distraction and fatigue. Users prefer stability over accuracy. — [Google Research](https://research.google/blog/modeling-and-improving-text-stability-in-live-captions/)
- **Overwhelming setup:** LunaTranslator is described as "requires patience". It has dozens of toolbar buttons, mitigated by letting users hide them. — [airmore.ai (secondary)](https://airmore.ai/ai-game-translation-tools.html); [LunaTranslator docs](https://raw.githubusercontent.com/HIllya51/LunaTranslator/main/docs/en/alltoolbuttons.md)
- **Separate history windows break flow.** — [LunaTranslator #2233](https://github.com/HIllya51/LunaTranslator/issues/2233)
- **Permission nags:** the macOS Sequoia monthly re-prompt cannot be made permanent by users. — [9to5Mac](https://9to5mac.com/2024/08/14/macos-sequoia-screen-recording-prompt-monthly/)
- **Tutorials:** up-front tutorials make tasks feel harder. — [NN/g](https://www.nngroup.com/articles/mobile-tutorials/)
- **Readability:** a drop shadow alone is insufficient; text can vanish on light backgrounds without a backplate (the XAG 104 example of white text on desert sand). — [Game Developer](https://www.gamedeveloper.com/audio/how-to-do-subtitles-well-basics-and-good-practices); [XAG 104](https://learn.microsoft.com/en-us/gaming/accessibility/xbox-accessibility-guidelines/104)
- **Slow animations:** ≥500 ms feels like "a real drag". — [NN/g](https://www.nngroup.com/articles/animation-duration/)

### Inferences (anti-pattern checklist for our design)
**Focus and input**
- Do not take focus on show, update, hover or click in Reading mode.
- Do not use a taskbar button or Alt+Tab entry for the overlay.
- Do not show modal dialogs in front of a game.

**Covering the screen**
- Do not cover the source text unless the user chose Cover mode.
- Do not let the box drift or resize on every new line.
- Do not let the overlay get lost off-screen with no reset.

**Text updates**
- Do not show the overlay's own text to OCR.
- Do not empty the box while waiting for the next translation.
- Do not use spinners over text, or rewrite text already shown in streaming mode.

**Look and animation**
- Do not use white text with only a drop shadow, or tiny default sizes. Avoid pure-white "glare" boxes on dark VNs; dark backplates should be the default.
- Do not use animations of 400 ms or longer, bouncy easing, or motion that cannot be turned off.

**Setup and settings**
- Do not use a first-run "tour", or ask for API keys or OCR engine choices before showing value.
- Do not show more than about 8 top-level settings, or toolbars with dozens of icons visible by default.

**Gamepad and touch**
- Do not depend on hotkeys alone; every action needs a mouse, gamepad and touch route.
- Do not use drag-only interactions (WCAG 2.5.7) or tiny resize hit areas (WCAG 2.5.8).

### Gaps
- Searches did not return actual Reddit threads from r/visualnovels, r/LearnJapanese or r/SteamDeck that complain about specific tools' overlay UX. The complaints above come from issue trackers, docs and secondary sources. A follow-up with a fresh search budget should mine Reddit and GitHub issues for Translumo, LunaTranslator, Decky Translator and Sugoi.
- I found no quantitative data on how often users of these tools hit focus-stealing or click-blocking problems.
