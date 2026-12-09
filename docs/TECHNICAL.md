# MiniCut technical notes

The full reference for MiniCut: how each feature works in detail, the processing behind playback, sound and export, project format versions, the test suite and the code layout. For an overview, screenshots and the shortcut list, see the [README](../README.md).

A lightweight Rust video editor for macOS, built around fast proxy playback, ripple editing, and direct video, audio and text controls. The interface uses egui with a native window; there is no browser or Electron runtime.

## Workspace

Media, preview, inspectors and timeline sit in subtly outlined, rounded panels with small gaps between them. Video, Audio and Text share the same sidebar width and heading style. Related controls are grouped into cards, with brighter section headings and quieter labels. Video adjustments are grouped as Light, Color and Detail; each audio processor and color wheel has its own card. The same hierarchy follows the chosen appearance and accent. A fixed footer holds symbol buttons, each explained in its tooltip: ↺ Reset, Copy style, Paste style and, at the right, ✓✓ Apply to all; in Audio → Dynamics, Bypass (a line around a box) follows Paste and lights while processing is bypassed for preview. Copy style keeps all of the shown clip's video and audio settings, including fades and its crossfade; Paste style puts the current tab's part of them on the selected clips (silent clips are skipped for sound) in one undo step, so one copy can be pasted tab by tab. What the last of these did ("Copied", "Pasted to 2 clips", "Applied to 8 clips") shows briefly in the space between.

## Optional tracks and audio automation

The timeline’s type, stacked-frame and waveform icons expand the text, B-roll and secondary audio lanes. Track heights animate smoothly. Double-click a lane to add an item at that position, or double-click an existing item to edit it. The two primary track icons switch emphasis between picture and waveform.

Open the **Text** icon below the video and audio inspector buttons, then choose **Add text**. Edit the title directly in this sidebar, choose a typeface, size, color and shadow, and drag the text in the preview to position it. Top, Center and Bottom offer quick placements. Titles support multiple lines and are rendered identically in preview and export. Modern and Mono are bundled fonts. Serif, Classic and Rounded use Georgia, Arial and Arial Rounded from macOS, with Modern as a fallback if unavailable.

Items on the text, top (B-roll) and music tracks behave like main-track clips:

- **Click** an item to select it (outlined in light green; main-track clips are deselected). **Delete** removes it; undo brings it back.
- **Drag** it left or right to move it along its track. It stops at its neighbours and at the end of the main track.
- **Drag near either edge** to trim it, as on the main track: within 24 points of the edge (half the item if it is narrow), a small light-green triangle appears in that bottom corner, and the pointer stays an ordinary arrow. Extending an item's right edge into the next item pushes that item, and the ones after it on the same track, forward, as on the main track, until the last of them reaches the end of the main track. Within one drag, pulling back lets them follow. Dragging the left edge left brings back earlier source (any amount for images and titles): the edge first moves left into any empty space before the item; once it meets the item before it (or the start), the item grows to the right instead and pushes the following items, as on the main track. Dragging the left edge right trims from the start, with the edge following the pointer. A video or sound item cannot extend past the start or end of its source; images and titles can be any length. At a boundary between two items, the selected one is grabbed.
- **D** splits the selected item at the playhead, like S on the main track, which stays untouched. The second part continues from the same point in the source.
- With a top-track or music item selected, the **Video** and **Audio** panels edit that item: adjustments, styles, color, transform (including Flip and Fill), stabilization, voice cleanup, EQ, compressor, Normalize and limiter all apply to it, in preview and export. Fades and crossfades remain for the main track. A top-track item has no sound and a music item no picture, so the other panel is greyed out. Edit on preview (the frame drawn on the picture) still works on main-track clips only.

Projects with settings on optional-track items are format version 12.

B-roll covers the picture while the primary sound continues. The secondary audio lane accepts a sound file or the audio from a video. Optional items and volume points use absolute timeline time. The primary edit sets the export duration.

Press **A** to show or hide gain automation. Hover over either audio lane and press **H** to add a point at the pointer. Away from the lanes, H adds a point at the playhead on the last active audio lane. Drag a point to change its time and gain, or drag the line between two points to carve a valley (or a plateau, dragging up): the two points stay, and two new points a sixth of the way in (at most half a second) follow the pointer, making short ramps. Dragging the flat floor or top of such a valley moves it as a whole. ⇧-drag a line to raise or lower both of its points together. Right-click a point to remove it. **⌘⌥-drag** across a waveform to place a point at each end. Automation works in playback and export even when the lines are hidden. Each lane’s automation is applied before its limiter. The limiter’s input gain and ceiling retain their own settings.

## Text

Select a text clip on the timeline to edit it in the Text panel. It has four tabs: **Text** (content, subtitle and the ready-made styles), **Style** (typography, background and decoration, each with an opacity slider), **Layout** (alignment, position and line height) and **Timing** (start, duration, fade in and fade out). The panel scrolls on shorter windows. Six preview cards offer Simple, Caption, Paper, Editorial, Underline and Accent looks. Caption uses white lettering on a rounded black background. Paper uses dark lettering on a warm white background.

Enable Subtitle for a second text field with its own size. The title and subtitle share their typeface, color, position and timing, and move together when dragged in the preview. Both fields accept line breaks. Backgrounds and decorations render into the export. Left, Center and Right alignment (each button shows lines lined up that way) line up the title and subtitle within their shared text box. A left-aligned title keeps its left edge where it is while you type or change its size or font, growing to the right; a right-aligned one keeps its right edge; a centred one grows from the middle. New text edits use project format 14, with defaults for older projects. **Fade in** and **Fade out** (up to 5 s each, together no longer than the title) blend the whole title, its background and decoration included, over the picture in preview and export; **Opacity** in the Typography card makes the lettering, its shadow and decoration see-through; the background's own **Opacity** does the same for the black or paper box. Titles with fades or transparency use format 16. **Line height** (Layout tab, Spacing card) sets the distance between lines of the title, and of the subtitle, from 0.7 to 2.5 times the type size; 1.2 is the default and the spacing of earlier titles. Titles with another line height use format 17.

Copy (⌘C), cut (⌘X) and paste (⌘V) work on the timeline when no text field has focus. With clips selected on the main track, they are copied in timeline order with all their settings; paste inserts them at the playhead, splitting the clip there, and selects them. With a text, top or music item selected instead, paste puts the copy at the playhead on its own track, after anything already there, shortened to fit before the next item or the end, and selects it; a pasted title is the one the Text panel then edits. MiniCut keeps the copy itself and puts a short note such as "MiniCut: 2 clips" on the system clipboard; copying text elsewhere afterwards replaces it, so ⌘V then does nothing on the timeline. Cut is copy plus delete, and every paste is one undo step.

Scrolling the timeline with a trackpad or mouse wheel moves it beneath the playhead. If it was playing, playback pauses while the scroll (including its momentum) lasts and resumes from the new spot 250 ms after it stops; a paused timeline stays paused.

## Open

Download the latest app from [Releases](https://github.com/pandaguin/MiniCut/releases). In the release archive, open **MiniCut/dist/MiniCut.app**. The prebuilt app is for Apple silicon Macs running macOS 12 or newer. FFmpeg and FFprobe must be installed; Homebrew locations are detected automatically:

```sh
brew install ffmpeg
```

Rust is only needed to build from source. After cloning or downloading the source, install the build prerequisites listed below and enable the launch scripts:

```sh
chmod +x Launch.command scripts/*.sh
```

To rebuild, double-click **Launch.command**, or run:

```sh
./scripts/build.sh
```

To cut a numbered release after bumping the version in `Cargo.toml` and `resources/Info.plist`, run `./scripts/release.sh`. It runs the tests, clippy and fmt, rebuilds `dist/MiniCut.app`, copies it to `dist/MiniCut-<version>.app`, and writes the source-and-app archive `dist/MiniCut-v<version>.zip`. It refuses to overwrite an existing release.

Build prerequisites:

```sh
brew install rust ffmpeg
```

The build script uses `.build/cargo` for its dependency cache. `Cargo.lock` fixes the resolved dependency versions. If downloading dependencies separately:

```sh
CARGO_HOME="$PWD/.build/cargo" /opt/homebrew/bin/cargo fetch --locked
```

The first build also downloads DeepFilterNet’s `deep-filter` 0.5.6 tool for Apple silicon (28 MB) into `.build/deps`, checks its SHA-256 and bundles it in the app; see `resources/THIRD_PARTY.md`.

## Editing

Import with **+ beside Media**, **⌘I**, or by dropping files into the window: video, images (JPEG, PNG, HEIC, WebP, TIFF, BMP, GIF) and audio (WAV, MP3, M4A, AAC, FLAC, AIFF, OGG, Opus, CAF). Imported items wait in the library; nothing is added to the timeline until you place it. The items an import brings in are selected, ready to drag onto the timeline together.

Folders import too: drop one on the window, or use the folder button beside **+** (**⇧⌘I**), which allows several folders at once. MiniCut walks each folder and its subfolders and imports the files with a known video, image or audio extension in Finder-like name order (clip 2 before clip 10). Hidden files and folders, links to folders, and packages such as `.app`, `.photoslibrary` or `.fcpbundle` are skipped. A folder with no media says so. One import takes at most 256 files; past that MiniCut says how many it left for another import.

**The media library** lists items one under another. The button at its bottom right widens it to the right (about half the window) and lays the items out in a grid, which is easier to look through; the same button narrows it again. The media icon left of the title folds the library to a 48-point strip, like the inspector's icon strip on the right, giving the preview the room; the strip's icon opens it again at its earlier width. The **search field** at its top narrows it to items whose names contain every word typed, in any case and order; × or Escape clears it. The **All · Video · Image · Audio** chips filter it further. Items the search or a chip hides leave the selection, so Delete never removes something you cannot see. Click an item to select it (outlined in the accent color). ⌘-click adds or removes one item, ⇧-click adds the run from the last clicked item, and dragging across empty space draws a box that selects every item it touches (hold ⇧ or ⌘ to add to the selection). Click empty space to clear. Then:

- **Drag it onto the timeline.** The lane it would land on lights up. On the main track it goes in at the nearest cut, shown by a green line, so clips are never split. On the top (B-roll) track or the music track it starts where you drop it.
- **Click ↘** for a small menu: choose the **track** (Main, or Top for video and images, or Music for sound) and **where**: at the beginning, after the current clip (on the optional tracks: at the playhead), or at the end.
- **Double-click** it to add it at the end of the main track.
- Whichever way an item goes onto the timeline (↘, double-click or a drag), the new clip or item is selected there and the library selection is cleared, so Delete then removes it from the timeline rather than deleting the library item.
- **Rename** it by double-clicking its name, by pressing Return, or from its right-click menu. Return keeps the new name, Escape the old one; the name is only MiniCut's label, the file is not renamed. One undo step.
- **Delete** the selection with Delete or Backspace (after a click in the library; otherwise those keys act on the timeline) or from the right-click menu. Clips and track items made from the deleted items are removed with them, in one undo step, and a notice says how many.

Dragging a selected item onto the main track brings the whole selection, in library order, one after another from the nearest cut; a badge on the dragged card shows how many. Optional tracks take the dragged item alone.

**HDR footage** (HLG, as recorded by iPhones and most Android phones, and PQ/HDR10) is tone-mapped to SDR Rec.709. FFmpeg builds such as Homebrew's lack zimg and libplacebo, so MiniCut writes its own 65³ LUT (once, into the cache): swscale converts the BT.2020 picture to full-range RGB, the LUT decodes PQ or HLG (with BT.2100's 1000-nit OOTF) to display light, maps BT.2020 to BT.709 primaries by desaturating out-of-gamut colors toward their luminance, puts HDR reference white (203 nits) at SDR white, rolls off highlights above 70% of white by the brightest channel so hues hold, and encodes with the BT.709 curve. The proxy is made this way, so preview, thumbnails and styles see SDR; export applies the same mapping to the original, so the result matches the preview. HDR items show an HDR mark in the library. The output stays SDR.

Recent iPhones record spatial audio as an extra APAC track, often before the stereo AAC one, and FFmpeg cannot decode APAC. MiniCut uses the first sound track this FFmpeg can decode (from `ffmpeg -codecs`) and keeps its stream index with the item when it isn't the first, so the proxy, lossless audio and export all read that track.

Images are still pictures of any length: on the main track an image becomes a 2-second still (trim its corners to change that), letterboxed like video; on the top track it covers the main picture for 2 seconds. A sound file on the main track plays its sound over a black picture. On the optional tracks an item fills the free space up to the next item or the end of the main track; if the spot is taken, it goes right after the item that is there (and after any items that follow back to back). The project's frame size comes from the first clip with a picture, in the project's **frame shape** (the button at the bottom right of the preview): Original keeps that clip's shape; 16:9, 4:3, 1:1, 9:16 and 4:5 keep its short side and set the other (a 1080p project in 9:16 exports at 1080×1920; the preview fits the shape within the proxy's 1280×720). Clips of another shape are letterboxed, and Fill covers the frame. The shape is stored in the project (left out when Original) and is one undo step.

| Input | Action |
|---|---|
| Space | Play / pause (at the very end, it plays the last 3 seconds; Home goes to the start) |
| Click on the timeline | Seek with a smooth slide toward the centered playhead; playback carries on from there if it was playing |
| Drag over the timeline | Select every segment touched by the selection box |
| Shift-click a segment | Add or remove it from the selection |
| Command-A | Select all segments |
| C | Cut at the playhead and ripple-delete the segment immediately before it |
| X | Cut at the playhead and ripple-delete the segment immediately after it |
| F | Hold the frame at the playhead for 1.5 s (a still), then continue from that frame |
| D | Split the selected text, top-track or music item at the playhead (the main track is untouched) |
| Drag a bottom corner | Trim or restore source footage; neighboring clips ripple |
| Scroll over the timeline | Move the timeline under the playhead |
| S | Split at the playhead |
| Command-click a clip | Split at the clicked position |
| Option-click a clip | Delete from that clip’s start to the clicked position |
| Command-drag a box across the track | Split at both horizontal edges |
| Option-drag a box across the track | Delete the boxed time interval across all intersected clips |
| Delete / Backspace | Delete all selected clips |
| Left / Right | Step one proxy frame; hold the key to keep stepping |
| Command-Left / Command-Right | Step ten frames |
| Shift-Left / Shift-Right | Step one second |
| Up | Start of the segment under the playhead, or of the previous one when already there |
| Down | Start of the next segment; after the last one, the end of the timeline |
| Command-Up / Command-Down | Start / end of the timeline |
| Command-Z / Shift-Command-Z | Undo / redo; selected clips stay selected (if the undo removes them, the clip under the playhead is selected) |
| Command-N | New project; previous session is retained as a recovery file |
| Command-O | Open project |
| Command-S / Shift-Command-S | Save / save as |
| Double-click a slider | Reset its value |

Under the preview, the transport buttons are, from left to right: start of the timeline, start of this or the previous segment, back ten frames, play/pause, forward ten frames, start of the next segment, and end of the timeline. Hold back or forward to keep stepping, ten frames at a time. Jumping to a segment, or to the start, keeps playback going; frame steps pause it, so you land on an exact frame. While playing, Up and the previous-segment button go to the previous segment's start if you are less than half a second into the current one, so repeated presses keep going back.

The normal arrow cursor stays unchanged while hovering or dragging a trim corner. The small corner triangle appears within 24 points horizontally and 22 points vertically of a clip’s lower left or lower right corner, at either the video/waveform boundary or the bottom of the linked track. Drag outward to restore footage, inward to shorten it. Restoration is limited by the original source, and a clip retains at least one frame. Each drag is a single undo step; Escape cancels it. At an existing cut, C deletes the preceding segment; at the timeline end, it deletes the last segment. C does nothing at the start.

Selection controls use Shift-click, preserving Command-click for splitting. Shift-drag adds a selection box to the current selection. Video and Audio controls apply to every selected segment. The panel shows the selected count; a dash marks mixed values, with the last selected eligible clip providing the starting position. Changing a control sets that value on the selection and preserves all unrelated per-clip settings. A wheel drag changes its hue and saturation; its Range is independent. Editing the EQ applies the displayed curve to the selection. Panel resets and wheel resets also apply across the selection, even when the reference clip is already at its default. Audio edits skip clips without audio. Each adjustment gesture is one undo step. A slider moved from its default fills its line in light green between the default and the handle; mixed values show no fill.

All deletions ripple: subsequent clips join automatically. Reverse-direction box gestures are supported. Option takes precedence if both modifiers are held. Source files are never modified. Splits inherit the original clip’s effects; each resulting clip can then be adjusted independently.

The window has no toolbar. Its black title bar shows the project's name in the middle; click the name or the pencil to rename it (Enter keeps the new name, Escape the old one; renaming is one undo step). A new project is named after the date and time it was created, such as "28 Nov 2026 10.52", and Save as and Export suggest that name for their files. Drag the bar to move the window and double-click it to zoom. Running jobs, such as imports and exports, show their progress and a cancel button at the right of the bar.

The icon bar at the right edge opens the Video, Audio and Text panels at the top. At its very bottom, beside the total running time, the **MiniCut icon** opens a small floating control pad with three rows of square buttons: Home, New and Open; Save, Export and Shortcuts; Undo, Redo and Settings. **Settings** (⌘,) chooses the appearance (System follows macOS; Light uses cool off-white panels; Dark) and one of eight accent colors (Sage, Mint, Sky, Lavender, Rose, Coral, Amber, Lime; Lavender, the light purple of the app icon, is the default) or a custom one typed as a hex code (#RRGGBB or #RGB, as it should look in dark mode; light mode uses a deeper shade of it), used for selections, highlights and active controls. Changes apply at once and are kept in `Settings.json` in MiniCut's support folder. Undo and Redo keep the pad open so you can step through history; the other buttons, Escape or a click elsewhere close it. Each button's tooltip shows its keyboard shortcut (Save as is ⇧⌘S).

**Home** shows the MiniCut logo and version, a **New project** card and a card for each project: the one open now first (marked Current), then projects you saved or opened recently, newest first, each with a thumbnail of its first clip, its name, when it was last saved, its length and its number of clips. Click a card to open that project (the current one takes you back to editing; so does Escape), or **Open…** to choose another file. Every project has its own file, so New project never replaces another: projects you have not saved elsewhere live in `~/Library/Application Support/MiniCut/Projects/`. The **⋯** button on each card opens Rename (edit the name on the card; Enter keeps it, Escape cancels), Duplicate (adds a "… copy") and Delete… (asks, then moves the project file to the Trash; media files are not touched). Deleting the open project opens the next one, or a new empty project. The recent list holds up to 30 projects and is kept in `Recent.json` in MiniCut's support folder; projects whose files were moved or deleted are left out. The Video and Audio icons open or close those panels.

The waveform button beside Timeline swaps the video and audio lane heights. The real audio waveform is generated in the background from the cached proxy, with signed peaks every 10 ms. It follows source offsets through splits and ripple deletions. The waveform reflects clip volume; it does not redraw the effects of EQ, noise reduction or compression. Its small envelope cache uses about 48 KB per minute of footage, rather than keeping decoded audio in memory.

The Audio panel’s **Adjust** tab has volume and voice cleanup; its **Dynamics** tab has the compressor, Normalize and the limiter (below); its **EQ** tab is a point equalizer (below). The **Fades** tab sets Fade in and Fade out for the sound, from and to silence, independent of the picture fades (see Transitions).

The Video panel's **Adjust** tab has, each with a small icon of what it does: **Exposure** (±2 stops), Brightness, Contrast, Highlights, Shadows, Saturation, Vibrance, Warmth, Tint, **Sharpen** (contrast-adaptive, so it brings out detail without halos), **Denoise** (FFmpeg's hqdn3d, fast enough for playback) and **Vignette** (darker corners, applied last). The number at the right of every slider can be clicked, which selects it for typing a value, or dragged left and right for fine changes (about a thousandth of the range per point). Double-click a row's icon to reset it. (Sliders in other tabs, which have no icon, reset by double-clicking the slider.) Noise reduction comes first and vignette last, so sharpening never amplifies grain and the corners darken the finished picture. Projects using exposure, sharpen, denoise or vignette are format version 10 and require MiniCut 0.16.0 or newer. Four color-balance wheels address Global, Shadows, Midtones and Highlights, with hue, saturation and tonal-range controls. Drag outward for a stronger color cast; double-click a wheel to reset it. Range widens the affected tonal region; Global range controls protection of the darkest and brightest pixels. The Video panel has four tabs: Adjust, Styles, Color and Transitions. Styles are two-column thumbnail cards with adjustable strength. Each thumbnail previews that look at full strength on a small frame from the middle of the selected clip, including its current adjustments and color wheels. Imported LUTs get previews too; changing the chosen look reuses those previews. Original, Warm film, Cool dusk, Soft fade and Mono retain their earlier behavior. Eight additional DAEDAL Film & Mono looks are bundled: Stock 250D, Stock 500T, Portrait 400, Reversal 100, Expired, Home movie, Mono silver and Mono contrast. These are creative Rec.709 film-inspired looks, not measured reproductions of specific film stocks. The downloaded pack contains eight tables; the website currently advertises ten. See `resources/THIRD_PARTY.md` for source and licensing.

Use **+ LUT** beside Styles to import one or more `.cube` files from any mounted drive. A single LUT applies immediately to selected clips; multiple files are added as choices. Imports are atomic and undoable. Supported files are standalone 3D CUBE tables with 2–65 points per axis, optional DOMAIN_MIN/MAX or LUT_3D_INPUT_RANGE, and up to 16 MB per file. 1D/shaper LUTs are rejected with an explanation. Use LUTs intended for corrected Rec.709 input: MiniCut does not automatically convert Log footage or infer the LUT’s expected color space.

Imported tables are embedded once in the project, so the source LUT can be moved or the SSD disconnected. Clips and undo history share table memory. Duplicate tables are reused; imported tables are bounded to 64 looks and one million color samples per project (about 12 MB of numeric table data). The project file limit is 128 MB. Projects using new styles or imported LUTs use format version 2 and require MiniCut 0.4.0 or newer; older projects still open normally.

Looks and color wheels are baked into one cached LUT on the decoder worker, with tetrahedral interpolation during preview. Legacy looks use 17³ samples; bundled looks use 33³; imported tables use at least 33³ and retain larger grid sizes up to 65³. The UI thread does not perform LUT generation or per-frame color processing. LUTs affect color and tone; they do not add grain, halation, or spatial film effects.

### Equalizer

The **EQ** tab works like the equalizers in GarageBand and Logic. It starts as a flat line from 20 Hz to 20 kHz, ±18 dB.

- Above the graph are the **preset** menu on the left and the EQ's on/off **light** on the right. The light works like the Dynamics lights: off plays the clip flat so you can compare, keeps its points and preset, and draws the curve and points in gray. It applies to export too.
- **⌘-click** adds a point (up to eight) where you click. **Drag** a point to move it: left and right is frequency, up and down is gain.
- **⌥-drag** a point to shape it: up makes it narrower, down wider (its width is measured where it reaches half its gain), and right flattens its top into a plateau of the same width; left makes it pointed again.
- The two end points start as hollow circles at 80 Hz and 12 kHz. Drag one up or down for a **shelf** that lifts or lowers everything beyond its corner. Drag it below the bottom of the graph for a **cut**: a high-pass at the low end, a low-pass at the high end. ⌥-drag up or down sets how sharp the corner is; for a cut, from 6 to 48 dB per octave.
- **Double-click** a point to remove it, or an end point to make it flat again.
- The line under the graph shows the frequency, gain, width and flat top of the point you are touching, or the end's shelf or cut. The faint line is that point's own shape; the bright line is the total.

**Presets**, most of them for speech recorded on phones and cameras:

| Preset | What it does |
|---|---|
| Voice clarity | Cuts below 80 Hz, a little less 250 Hz mud, more presence at 3.5 kHz and air above 10 kHz |
| Deep voice | For lower voices: cuts below 70 Hz, thins 200 Hz, adds clarity at 3 kHz |
| Bright voice | For higher voices: cuts below 100 Hz, presence at 5 kHz, a small dip at 7.5 kHz against harsh S sounds, air above 12 kHz |
| Podcast | Warmth at 150 Hz, less boxiness at 400 Hz, a broad presence lift at 4 kHz |
| Wind and rumble | A steep 24 dB/oct cut below 120 Hz |
| Room boom | Less of the boomy 180 Hz build-up of small rooms |
| Hum 50 Hz / Hum 60 Hz | Narrow cuts at mains hum and three harmonics |
| Sibilance | Softens S and T sounds around 7 kHz |
| Telephone | Only 400 Hz to 3.4 kHz |
| Music | More lows and highs, slightly less low-mid |
| More bass / Less bass / More treble / Less treble | ±6 dB shelves |

A preset is a starting point: edit any point afterwards, and the menu shows Custom.

The curve you see is what you hear: MiniCut computes it and hands it to FFmpeg's linear-phase FIR equalizer, adding extra points around each bell and corner. The filter's length follows the narrowest point, up to a third of a second, so narrow hum cuts stay accurate (about 15 dB deep at 50 Hz in the tests, with 40 Hz untouched).

Projects using the point equalizer, or with the EQ turned off, are format version 8 and require MiniCut 0.14.0 or newer. EQ settings from before 0.14 (the five-band EQ and the 16-point curve) are not carried over: those clips open with a flat EQ. The earlier curve did not work as drawn anyway, because FFmpeg's log-log interpolation applied the 20 Hz point's gain to every frequency.

### Dynamics

The **Dynamics** tab works like a small pedalboard: **Compressor**, **Normalize** and **Limiter** each have a light at the right of their title. Click it to turn that stage on or off; its settings are kept while it is off. They are applied in this order, with Volume between Normalize and the limiter.

- **Compressor** evens out loud and quiet moments. Pick a profile and an amount:
  - **Gentle**: 2:1, 15 ms attack, 180 ms release, wide knee. Light leveling that keeps speech natural.
  - **Voice**: 3:1, 8 ms, 120 ms. Evens out speech while keeping consonants clear. This is the default.
  - **Podcast**: 5:1, 4 ms, 80 ms. Dense, upfront, radio-like speech.
  - **Music**: 2:1, 30 ms, 300 ms, widest knee. Keeps punch and avoids pumping.

  **Amount** sets where compression starts, from −8 dBFS (0%) to −36 dBFS (100%); the panel shows the threshold. Make-up gain is automatic: half the reduction a full-scale signal would get. Detection is linked across both channels.
- **Normalize** brings each clip to a loudness target: **−14 LUFS** (YouTube and most streaming, the default), **−16 LUFS** (podcasts and Apple), **−23 LUFS** (EBU R 128 broadcast) or **Peak −1 dB** (highest true peak at −1 dBTP). Each clip's integrated loudness (ITU-R BS.1770, gated) and true peak are measured once in the background, after voice cleanup, EQ and the compressor, and cached by those settings. The panel shows the measurement and the resulting gain. Changing the target needs no new measurement; changing the sound settings measures again, and the clip keeps its previous gain meanwhile. Export measures anything missing first. Normalize changes its own gain, not the Volume slider, so Volume stays a trim on top.
- **Limiter** keeps true peaks at or under the **Ceiling** (−12 to 0 dBTP, default −1). Peaks between samples are found with 4× oversampling, and a 5 ms lookahead lowers the gain smoothly before each peak, so it adds no clicks; it recovers over about 100 ms. **Gain** (0 to +18 dB) drives the sound into the limiter to make it louder. The limiter is on by default, as before.

**Meters.** While playing, each stage shows its gain reduction, and **Output** shows the momentary loudness (400 ms, LUFS) and peak of what you hear. **Bypass** plays the sound without compressor, Normalize and limiter so you can compare. It switches instantly, with no gap, because playback prepares both versions side by side. It affects preview only, never export, and the Output meters then show the unprocessed sound.

These stages run in MiniCut itself rather than in FFmpeg, so preview and export use the same code. Each span is decoded with up to half a second of the clip's earlier sound, so the compressor and limiter have already settled when playback starts mid-clip or after a cut. Projects using the compressor, Normalize or limiter Gain are format version 7 and require MiniCut 0.12.0 or newer. Older projects open with their Compression amount on the Voice profile; the old Normalize, which wrote a peak gain into Volume, keeps those Volume values.

**Voice cleanup** uses DeepFilterNet3, a neural speech enhancer. The first time cleanup, Normalize or export needs a video's audio, MiniCut decodes the original into a lossless 32-bit float WavPack cache at the editor's 48 kHz stereo format. This avoids proxy AAC compression and preserves floating-point headroom. It is not a bit-identical archive of a source recorded at another sample rate or channel layout: resampling/downmixing still follows the editor's stereo format.

Cleanup takes its input from that cache, in 90-second chunks with a 10-second warm-up and 50 ms crossfaded seams. Its pinned CLI accepts float input but emits 16-bit PCM, stored losslessly as FLAC. Processing quality and this tool's output precision are separate from the lossless source cache. Memory used for cleaning does not grow with recording length; preparation time depends on the machine. Temporary decoded audio uses disk space proportional to duration and is removed when the job finishes or is cancelled.

The new source-derived cache ignores older proxy-derived `voice-dfn3-v1.flac` files. Reconnect the original drive for the first preparation; completed caches remain usable offline. Preview uses lossless audio once available and plays unprocessed proxy audio while preparing. Strong cleanup can remove music and ambience. The amount keeps its existing curve: 0 is off, 0.5 leaves the original 18 dB down (about 87% cleaned audio), and 1 leaves it 36 dB down. Changing strength reuses the cleaned recording.

Background cleanup, loudness measurement and export share preparation per recording. Loudness measurement waits for the selected cleanup; export also waits and never substitutes proxy-derived audio for a missing lossless cache. Waiting jobs can be cancelled independently. Failed preparation has a Retry button. Private temporary folders prevent concurrent jobs or app instances from deleting one another's working files.

## Still frames

**F** holds the frame under the playhead: the clip is split there, a 1.5-second still of that frame is inserted, and the clip continues from the same frame afterwards, so later clips move 1.5 s later. On a cut it holds the next clip's first frame; at the end of the timeline, the last frame. The still is selected, and one undo removes it.

A still is a clip like any other: it keeps the clip's picture adjustments, look, transform and stabilization, and can have fades and crossfades. It is silent, shows "Still" in its audio lane, and can be trimmed from either corner to any length up to ten minutes, regardless of the source. Projects with stills or flips are format version 9 and require MiniCut 0.15.0 or newer.

## Transform

The Video panel has six tabs in two rows: Adjust, Styles, Color / Transform, Stabilize, Transitions. The **Transform** tab has:

- **Flip ↔** mirrors the picture left to right and **Flip ↕** turns it upside down. Flips come first, so crop sides are the sides you see. Each is a toggle, lit while on.
- **Fill** enlarges the picture, keeping its shape, until the kept (cropped) part covers the whole frame, centered and upright. A 4:3 or vertical video in a 16:9 project fills the width; the top and bottom are cut off. With several clips selected, each fills by its own shape.
- **Speed** plays a main-track clip from 0.25× to 4× (presets 0.25×, 0.5×, 1×, 1.5×, 2× and 4×, or the slider). A clip keeps the stretch of footage it shows: at 2× it takes half as long on the timeline and the clips after it ripple; slowing it down never runs it past the end of its source. Splits, trims, stills and waveforms follow the speed. The picture is retimed with `setpts` before frames are picked, and the sound with chained `atempo` stages (0.5–2 each), so pitch is kept; Normalize measures the footage at its own speed. Stills and top-track or music items have no speed. Projects with speed changes are format version 15.
- **Size** (10–400%), **Rotation** (−180° to 180°, clockwise) and **Position X / Y** (as a share of the frame) move the picture around its center.
- **Crop** removes a share of the picture from each side (L, T, R, B, typed or dragged in %). Like a trim, the removed edges turn black and the rest stays in place. Aspect buttons lock the crop’s shape: Free, Original, 16:9, 4:3, 1:1, 9:16 or 4:5. Choosing one keeps the largest centered area of that shape; later crops keep it, adjusting the other sides around their center.
- **Edit on preview** (also turned on by using any transform control) draws a light-green frame on the preview while the selected clip is under the paused playhead: drag inside it to move, a corner dot to resize, the round handle above it to rotate (snapping to 0°, ±90° and 180°), or the thick bar in the middle of a side to crop that side. Each drag is one undo step and applies to all selected clips, like the sliders. Clicking elsewhere on the preview still plays and pauses.

Transforms are stored relative to the frame, so preview and export match at any resolution. They render as black crop boxes and a single resample of the frame (bilinear in preview, bicubic in export); untransformed clips skip both. Reset and Apply to all on the Transform tab apply to the transform. Projects with transforms use format version 5 and require MiniCut 0.10.0 or newer.

## Stabilization

The **Stabilize** tab offers Off, **Minimal**, **Standard** and **Maximum**. Each level smooths the camera’s path more strongly and zooms in to make room for the corrections: it crops 5%, 10% or 15% of the picture (zoom 105%, 111%, 118%). Corrections are limited so the zoomed window never leaves the picture, so no black corners appear; very strong shake beyond the margin is reduced rather than removed.

This FFmpeg build has no vid.stab, and vid.stab’s data is tied to one resolution and frame rate, so MiniCut uses the same two-pass approach itself. The first time a clip of a video is stabilized, its proxy is analyzed once in the background (about 500 frames per second, so 27 minutes takes under two minutes). Each frame is compared in a 640-pixel grayscale copy with a reference frame that is renewed every second, or sooner when the picture has moved or tilted a lot, so small errors do not add up into a slow drift. A coarse-to-fine search finds the overall shift, then 24-pixel blocks are refined to a fraction of a pixel and combined in a robust fit of shift and rotation; scenes too flat for rotation fall back to a shift. This is precise enough for the slight sway of a phone on a tripod in the wind, which moves the picture only one or two pixels. The result is cached next to the proxy and reused by every clip and level. Until it is ready the panel shows progress and clips play unstabilized; export waits for it. The camera path is then smoothed with a Gaussian window (sigma 1.5, 2.5 or 4 s), and each frame’s zoomed window is moved and rotated to follow the smooth path. MiniCut does this warp itself with sub-pixel bilinear sampling on every frame, in preview and export alike, relative to the picture, so preview and export match at any resolution and frame rate. Stabilization happens before style, color and transform. Projects using it are format version 6 and require MiniCut 0.11.0 or newer.

## Transitions

Select one or more clips and open **Video → Transitions**. Fade in and Fade out set image fades from/to black; Crossfade blends picture and sound into the next clip. Durations are in seconds, quantized to one proxy frame, with a five-second maximum and shorter limits for short clips. Zero disables a transition. The last clip has no outgoing crossfade.

Crossfades are centered on the cut and preserve the timeline length. They use extra source frames before/after the selected source interval where available; at a source boundary the edge picture is held and missing audio is silent. Both clips retain their individual adjustments. Setting a crossfade clears the outgoing fade-out and incoming fade-in. Setting either black fade clears the conflicting crossfade. Durations are clamped to keep transitions from overlapping within a clip. Black fades leave audio unchanged.

Sound has its own fades in the **Audio** panel’s **Fades** tab: Fade in and Fade out ramp linearly from and to silence, up to five seconds each, and together never longer than the clip. They are independent of the black fades and of crossfades. A crossfade keeps them, and inside a crossfade the outgoing sound carries both its fade and the blend. Splitting removes sound fades at the new cut, like black fades.

Transition edits apply across the selection, skip an ineligible final clip for crossfades, and form one undo step including changes at neighboring joins. Splitting preserves fades on the original outer edges; trimming shortens transitions when needed. Deleting a crossfade destination removes that crossfade. Reset affects only the current tab: Transitions resets picture transitions, and the Audio Fades tab resets sound fades. Projects with transitions use format version 3 and require MiniCut 0.5.0 or newer. Projects with sound fades use format version 4 and require MiniCut 0.6.0 or newer.

## Color on screen

MiniCut tags its window as sRGB, so macOS color-manages the preview and interface like Preview, Safari or QuickTime. Without that tag (before 0.9.1) a wide-gamut Display P3 Mac showed the preview's sRGB/Rec.709 colors unconverted, noticeably more saturated than the exported video. Brightness and contrast were not affected. QuickTime shows Rec.709-tagged video slightly lighter than browsers and YouTube do; exports use the standard Rec.709 tags YouTube expects.

## Export

**Export** (in the control pad under the MiniCut icon at the bottom right, or ⌘E) renders the edit from the original videos, not the proxies, with the same adjustment, style, color balance, fade, crossfade and audio settings as preview. Export uses original-resolution frames and the lossless source audio cache. Choose:

- **Format:** Video (MP4), MP3 or WAV.
- **Range:** the whole timeline, or only the selected clips. Selected clips are joined in timeline order; a crossfade is kept only between two selected neighbors.
- **Resolution** (video): Source, 4K 2160p, 1440p, 1080p or 720p, keeping the source aspect ratio (the short side is the chosen size, so portrait footage works too). Sizes above the source are marked as upscaled.
- **Frame rate** (video): Source follows the first exported clip, with explicit 23.976, 24, 25, 29.97, 30, 50, 59.94 and 60 fps choices. New imports retain their source rate for offline use. Older projects probe the connected source, falling back to 30 fps when no source-rate metadata is available. Mixed-rate footage is converted to the chosen constant output rate.
- **Quality** (video): High, Standard or Smaller, from YouTube’s recommended SDR bitrates (2160p 40 Mbps, 1440p 16, 1080p 8, 720p 5) × 1.5, × 1 or × 0.6. Rates above 30 fps receive 1.5 times the bitrate.
- **Encoder** (video): Apple hardware (VideoToolbox, fast) at that bitrate, or x264 `slow` (CRF 17/20/23, capped at twice that bitrate), which is slower and slightly better per bit.
- **MP3** at 320 or 192 kbps; **WAV** at 24 or 16 bit (16-bit is dithered).

Video files are H.264 High, 4:2:0, Rec.709-tagged, at the chosen frame rate with a roughly half-second GOP, AAC-LC 384 kbps 48 kHz stereo, in MP4 with fast start, which matches YouTube’s upload recommendations. The window shows the chosen range’s dimensions and missing sources. Hardware encoding shows its target bitrate and estimated file size; x264 shows CRF and the actual maximum bitrate, with file size described as content-dependent.

The export renders one clip or transition at a time and streams frames into a single encoder, so memory does not grow with edit length. Memory and CPU throughput still grow with output resolution and rate. Both dry and cleaned sound come from the lossless source-audio path. Progress and Cancel appear in the toolbar; a cancelled or failed export leaves no partial file. If an original is offline, the window names it; connect its drive, or allow exporting their pictures from the proxies when lossless audio is already cached. Audio-only export can use completed lossless caches with the source drive disconnected. Saving in the source folder is allowed; choosing an imported source file itself (including symlink/hard-link aliases) is rejected. Cancelled or failed exports preserve the previous destination file.

## External SSDs and proxies

Choose files directly from any mounted drive using the native file panel or drag-and-drop. File panels (import, locate, LUTs, open, save) open as a sheet on the window, which also keeps MiniCut stable when the panel is opened while another app is active. Originals remain on that drive. MiniCut makes a local H.264/AAC proxy, constrained to 1280 × 720 at 30 fps, with frequent keyframes for seeking. Smaller footage is not deliberately upscaled. Import jobs run sequentially in the background. Version 0.1.1 requests macOS hardware decoding and encoding, with hardware-encode-only and software fallbacks for unsupported inputs. Frame-rate reduction happens before fast bilinear proxy resizing. The UI shows proxy percentage, an estimated remaining time when available, and a cancel button. The timeline still waits for the entire proxy to finish; importing is a video conversion, not simply a file transfer.

Video playback and scrubbing use the proxy. Audio uses the lossless cache when prepared, otherwise the proxy until preparation completes. Each active playback span uses a three-frame video queue and at most twelve 1,024-frame stereo audio blocks. A crossfade decodes at most two sources and blends on its worker. The next span is prefetched up to one second before its boundary with the same bounded queues, so at most two spans are prepared at a time. Its audio is queued on the same output behind the current span, which ends exactly on its last sample, so spans join without a gap; video follows the played-sample clock. Style thumbnails use 160 × 90 frames generated in the background. Decoded playback buffering therefore does not grow with video length. Waveform envelopes grow modestly with duration. This does not imply a fixed total memory ceiling: the UI, FFmpeg decoders, filters, hardware drivers and thumbnail textures have their own allocations. There is no measured performance guarantee for arbitrary 4K/8K camera formats yet.

Proxies are reused based on the original file’s path, size and modification time. They live in `~/Library/Caches/MiniCut/proxies-v1`. An 8 GiB best-effort cleanup removes old, unused proxy directories; media in the open project is protected, so a large active project can exceed that limit. macOS can also clear caches. If a proxy is missing, reconnect the source and use the rebuild icon. If the source has moved or the volume name changes, use the offline icon to locate the same video. Cached proxies remain editable while an SSD is disconnected. Relinking requires the replacement to be at least as long as the original; choose the same recording to preserve edit accuracy.

## Project files

`.minicut` files contain source/proxy paths, clip intervals, effects and any imported LUT tables, not the media itself. Saving a project does not copy or bundle its video files. Autosave writes atomically after edits to the project's own file and to `~/Library/Application Support/MiniCut/Autosave.minicut`; the app reopens the last project on startup (its file is recorded in `Current.json`). New/open also retains the preceding session as `Previous.minicut`. Save as moves a project from MiniCut's Projects folder to the file you choose. The playhead is saved with the project (`playhead`, written only when it is not at the start) whenever the session is written, including on quit and before opening another project, and the project opens there again; moving it is not an edit, so it is not part of undo. Play with the playhead at the very end plays the last 3 seconds (`END_REPLAY`) instead of starting over. Undo is bounded to 100 snapshots and is session-only.

## Current boundaries

- The primary video determines the project length. Optional B-roll, secondary audio and title items can overlap across tracks. Items on the same optional track occupy separate intervals.
- Several items on one optional track can be selected together (`LayerUi::group`, with `selected` the one the panels show): ⇧- or ⌘-click toggles an item, and a drag that starts on empty lane space draws a box that selects every item it touches (⇧ keeps the earlier selection). Dragging the middle of one of them moves them all by the same amount, from where they were when the drag began, stopping as a block at the start, the end or any unselected item; the trim ends of a grouped item take at most a quarter of its width each, so even a narrow one can be grabbed. Copy and Delete take the whole group. In the Text panel, a change to the look of the shown title is copied to the others field by field (`carry_style`, which compares the typography before and after the edit as JSON); each title keeps its own words, timing and aligned edge, fades are fitted to its length, and the whole change is one undo step.
- The optional tracks follow edits to the main track. Inserting clips (from the library, by pasting, or a still with F) moves every item that starts at the insertion point or later, and the volume envelope, by the inserted length; the envelope holds its level across the new stretch. An item already playing at that point stays where it is. Deleting clips or a stretch of time moves later items back by the removed length; items wholly inside the removed stretch are removed with it, and items partly inside lose the overlapping part (one that started inside also skips that much of its source). Trims work the same way, at the edge being trimmed: trimming removes that stretch from the other tracks, extending adds room there; during a drag the tracks are recomputed from where they were when it began, so the result is exact however long the drag. A speed change keeps the other tracks on the footage: an item that starts on the clip moves to the same moment of it (halfway in stays halfway in), the volume points over it scale the same way, and everything after the clip moves by the change in length. Items keep their length unless they would now overlap the next item on their track or run past the end, in which case they are shortened, and a title's fades shorten with it if needed. Rearranging clips takes the optional tracks along: an item goes with the clip it starts over (to the same moment of it) and keeps its length, so items over the clips that slide into the gap slide with them; where that brings two items on a track together, the earlier one is shortened. The volume envelope stays where it is.
- **Rearranging:** a drag that starts on a clip that is already selected (with no modifier keys and away from its trim corners) picks up every selected clip. A green line marks the cut they will go to, the nearest one to the pointer, and a faint block follows the pointer. On release they move there, keeping their order, the playhead goes to the first of them and they stay selected; one undo step. Crossfades survive only between clips that are still next to each other. A drag that starts on an unselected clip or on empty space draws a selection box as before, and a click on a selected clip still seeks.
- Editing time remains quantized to the 30 fps proxy. Export samples original video at the chosen rate; 60 fps output contains native source frames, not duplicated proxy frames. Global frame boundaries prevent accumulated duration drift at cuts. An export duration may differ by less than one output frame because a final partial frame is rounded up. Export is H.264 SDR only (no HEVC, ProRes or HDR).
- HDR (HLG or PQ) footage is tone-mapped to SDR Rec.709 with a fixed curve (reference white to SDR white, a 1000-nit highlight roll-off); there is no HDR output and no per-clip tone-mapping control. iPhone Dolby Vision is read through its HLG base layer.
- Playback joins clips and transitions without gaps once the next span is prefetched. Seeking still starts fresh decoders; unusually slow filters or disks can still cause buffering, and a span shorter than its decoder startup time can still pause briefly.
- Effects preview is throttled during dragging; one static thumbnail is repeated along each clip rather than decoding a moving filmstrip. Waveforms are generated separately in the background.
- The app is locally ad-hoc signed, not notarized or packaged for public distribution. FFmpeg remains an external dependency. The bundled noise reduction tool is Apple silicon only.

## Development and validation

```sh
export PATH="/opt/homebrew/bin:$PATH"
export CARGO_HOME="$PWD/.build/cargo"
cargo test --offline
cargo clippy --offline --all-targets -- -D warnings
cargo fmt --check
```

UI event tests cover fast pointer drags, marquee and Shift-click selection, preserved Command-click splitting, Command-A, bulk deletion, C, left/right corner restoration, one-step undo, Escape cancellation, and smooth click motion with ripple scroll compensation. The model tests cover frame boundaries, source offsets, inherited effects, reverse selections, deletion across cuts, ripple behavior, undo/redo and serialization. The media integration test creates synthetic 1080p video with audio; it checks the 720p proxy/cache, video filters, audio filters, loudness measurement, waveform caching/cancellation, EQ attenuation, grading output, path escaping and project reopening with the original unavailable. The transition tests cover conflict resolution, batch undo, short clips, source-edge holding, black endpoints, mixed aspect ratios, sample-level audio blending, sound fades (including inside a crossfade and when seeking mid-fade) and matching continuous playback when seeking inside a crossfade. The export test renders synthetic 640×360 originals (with 320×180 proxies) to MP4, WAV and MP3 and checks codec, profile, size, frame count, Rec.709 tags, the fade from black, clip colors against the source, a crossfade, sample-exact sound, selected-clip export without the outside crossfade, upscaling, and offline originals. The noise reduction test runs the real tool on spoken audio over noise (a tone fallback exercises preparation and alignment when macOS speech synthesis is unavailable; speech-preservation assertions then require a separate listening test): the cleaned copy keeps length and alignment, is cached, lowers noise by more than 15 dB at full strength while keeping speech level, blends by amount, matches continuous playback after a seek and feeds Normalize. A dynamics test sends a quiet, uneven speech-like clip through the Voice compressor, Normalize −14 LUFS and the limiter and checks the loudness (within 1 LU) and true peak (at or under −1 dBTP) in preview and in a WAV export, that both match sample for sample within 0.001, and that Bypass hears the unprocessed sound. Unit tests check the loudness meter against the BS.1770 reference tone, that the limiter holds true peaks under the ceiling without jumps and leaves quiet passages untouched, that the compressor reduces loud parts more than quiet ones, and that old Compression settings convert. A UI test clicks each Dynamics light on and off. Optional-track tests select a top-track item, move it, trim both edges within its source and neighbours, delete it and undo; batch edits reach selected items but not titles; and a top-track item's own exposure and a music item's own volume show in the rendered picture and sound. An adjustment test renders exposure up and down, a vignette that darkens the corners but not the center, and sharpen and denoise leaving a flat gray flat. A still-frame test inserts a still in moving footage and checks that every frame of it is the held frame, that it is silent, and that the clip resumes from that frame with its sound; model tests cover stills mid-clip, on a cut and at the end, splitting, trimming past the source and stills of stills, and a UI test presses F and undoes it. Transform tests also render Flip ↔, Flip ↕ and a flipped crop in preview and export, and check Fill for wider, vertical and cropped pictures. Library tests import a picture, a sound file and a video, check an image's proxy size, that it holds its picture for its whole length without sound on the main track and covers the main picture on the top track, that a sound file on the main track shows black with its sound, and that the frame size follows the first picture; MP3s with cover art and at 22 kHz import with all of their sound in the lossless 48 kHz copy; a UI test selects an item, adds it with the ↘ menu and drags it onto the timeline at the nearest cut; another ⌘-clicks and box-selects two items, deletes them with their clips and undoes it, renames one with Return, widens the library into a grid, and folds it to a strip and back. An HDR test imports an HLG clip and checks that its proxy and its export put reference white near SDR white with neutral greys; unit tests check the PQ and HLG curves, out-of-gamut green and the LUT size. Equalizer tests check bell, plateau, shelf and cut shapes, that the busiest curve stays within FFmpeg's limit of about 100 points, and that every preset is valid; a UI test adds a point with ⌘-click, drags it, shapes it with ⌥-drag, drags an end into a cut and removes a point by double-clicking; an audio test renders tones through Hum 50 Hz and Wind and rumble and checks the notch, the cut and an untouched 1 kHz. Playback tests cover spans ending on their exact last sample, silent span startup without false underruns, and killing a decoder while another thread waits on it. A background preview test covers bundled/imported styles and cache reuse. A stabilization test shakes a textured picture by a known random walk and checks that Standard reduces shake by more than three times in preview and in 30 and 60 fps exports; unit tests check motion estimation against a known shift and rotation and that corrections never leave the picture. The transform tests render a two-colour picture through preview and export with size, crop, rotation, position and a locked square crop and check both place it identically; a UI test drags the preview frame to move, resize and crop with one undo step each. Fidelity tests verify sample-exact 24-bit original audio through WAV export, lossless floating-point headroom, shared cleanup jobs, normalization waiting, source-file/alias protection, cancellation preserving an existing export, cached offline audio, native 60 fps frames and fractional frame counts across edits/transitions. Software exports are tested independently of VideoToolbox availability. Tests write only under `.build/test-media` or private temporary test directories.

`MINICUT_FFMPEG_DIR`, `MINICUT_DEEPFILTER`, `MINICUT_CACHE_DIR` and `MINICUT_DATA_DIR` can override the FFmpeg directory, the deep-filter tool, and proxy and session locations for isolated testing.

Code is separated into `model.rs` (edits/history), `media.rs` (import/cache/project IO/analysis), `playback.rs` (bounded decoder workers/audio clock), `adjustments.rs` (field-level batch edits), `equalizer.rs` (point EQ shapes, presets and the FFmpeg curve), `dynamics.rs` (compressor, true-peak limiter, loudness meter and span mixer), `loudness.rs` (Normalize measurement and cache), `grading.rs` (grading composition and tonal masks), `lut.rs` (validated CUBE assets and interpolation), `waveform.rs` (streamed peak envelopes), `voice.rs` (lossless source audio, DeepFilterNet cleaning and blending), `jobs.rs` (shared preparation and private scratch directories), `rate.rs` (rational frame rates), `export.rs` (export settings and the span-by-span render from originals), `controls.rs` (EQ/wheel widgets, lights and meters), `display.rs` (sRGB window color management), and `app.rs` (UI/gestures). `transform.rs` holds crop/size/rotation/position math and filters, `stabilize.rs` measures motion and builds per-frame stabilization commands, `transitions.rs` handles transition conflicts and duration limits, `render.rs` builds bounded one- or two-clip spans, and `styles.rs` generates thumbnail previews. A future performance step is replacing process-per-seek decoding with a persistent decoder.

The generated icon is included both in the macOS bundle and as the runtime viewport icon, preventing the UI framework’s default icon from replacing it in the Dock.
