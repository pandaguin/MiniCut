<p align="center">
  <img src="resources/MiniCut.png" width="112" alt="MiniCut icon">
</p>

<h1 align="center">MiniCut</h1>

<p align="center">
  A small, fast video editor for macOS.<br>
  Cut, trim, add titles and music, color your shots, clean up voices and export for YouTube, all in a native app.
</p>

<p align="center">
  <a href="https://github.com/pandaguin/MiniCut/releases/latest"><b>Download the latest release</b></a>
  ·
  <a href="#keyboard-shortcuts-and-tips">Shortcuts</a>
  ·
  <a href="docs/TECHNICAL.md">Technical notes</a>
</p>

![MiniCut editing a project in dark mode](docs/screenshots/editor-dark.jpg)

## Why MiniCut

- **Fast on any footage.** MiniCut makes a light 720p proxy of each video, so even 4K files from an external SSD scrub and play smoothly. Export always goes back to the originals at full quality.
- **Editing that stays out of your way.** Every delete closes the gap automatically, the playhead stays in the middle, and most edits are a single key: S splits, C cuts, F holds a frame.
- **Picture and sound in one place.** Light and color adjustments, film looks, color wheels, crop and stabilization; voice cleanup, an EQ, a compressor, loudness normalization and a limiter.
- **Native and light.** A Rust app with no browser engine inside. Projects save themselves as you work.

## Install

1. Download the latest zip from [Releases](https://github.com/pandaguin/MiniCut/releases/latest) and open **MiniCut/dist/MiniCut.app** inside it. Move it to Applications if you like.
2. MiniCut uses FFmpeg for reading and writing video. Install it once with [Homebrew](https://brew.sh):

   ```sh
   brew install ffmpeg
   ```

3. The app isn't notarized by Apple, so the first time, **right-click it and choose Open** (or allow it in System Settings → Privacy & Security).

Requires a Mac with Apple silicon and macOS 12 or newer.

## Features

### A timeline built for quick edits

- **Ripple editing:** removing anything closes the gap, so your edit never has holes.
- **Split, cut and trim** with one key or one gesture: S splits at the playhead, ⌘-click splits where you click, ⌥-drag removes a stretch of time across clips, and dragging a clip's bottom corner trims it (or brings back footage you trimmed).
- **Freeze frames:** F holds the current frame for 1.5 seconds, then the clip carries on.
- **Precise navigation:** frame-by-frame with the arrow keys, jump between cuts with ↑ and ↓.
- **Select several clips** and change them all at once; unlimited undo for the session.

### Media library

Import videos, photos and sound files with **+**, ⌘I or by dropping them on the window. To bring in a whole card or shoot folder, use the folder button beside **+** (⇧⌘I) or drop the folder itself: MiniCut imports every video, photo and sound file inside it and its subfolders, in name order, and skips everything else. Everything waits in the library until you drag it where you want it; type in its search field to find an item by name. Works directly from external drives: originals stay where they are.

### Titles, B-roll and music

Three extra tracks open from the icons beside the timeline:

- **Text:** titles with a subtitle, six ready-made styles (Simple, Caption, Paper, Editorial, Underline, Accent), fonts, colors, shadows, backgrounds, alignment, line height, transparency for the lettering and its background, and fade in and out. The Text panel has Text, Style, Layout and Timing tabs. Select several titles (⇧-click, or drag a box across the text lane) to move them together or change their look all at once. Drag a title on the preview to place it.
- **Top track (B-roll):** cut-aways that cover the picture while the main sound keeps playing. Images there are layers over the video, such as logos and picture-in-picture: the **Image** panel sets their size, one of nine places, rotation, opacity, a removed white or black background, and fades. Transparent PNGs let the video show through. With the panel open, drag the image on the preview to move it, resize it from a corner, rotate it or crop it.
- **Music:** a soundtrack under your clips, with **volume points** to duck it under speech.

Items on these tracks move, trim and split like clips (D splits the selected item).

![Titles and the Text panel in light mode](docs/screenshots/editor-light.jpg)

### Picture

The **Video** panel has six tabs:

| Tab | What it does |
|---|---|
| **Adjust** | Exposure, brightness, contrast, highlights, shadows, saturation, vibrance, warmth, tint, sharpen, denoise and vignette |
| **Styles** | Film looks with live thumbnails, including eight DAEDAL film and black-and-white looks, plus your own `.cube` LUTs |
| **Color** | Color wheels for the whole picture, shadows, midtones and highlights |
| **Transform** | Flip, fill, size, rotation, position, speed (0.25× to 4×, sound keeps its pitch) and crop with aspect-ratio presets, also directly on the preview |
| **Stabilize** | Smooths camera shake at three strengths |
| **Transitions** | Fades from and to black, and crossfades between clips |

The shape button at the bottom right of the preview sets the frame for the whole project: **Original** (the first clip's shape), **16:9**, **4:3**, **1:1**, **9:16** for phones, or **4:5**. Preview and export follow it, keeping the source's short side, so a 1080p project in 9:16 exports at 1080×1920.

<p align="center">
  <img src="docs/screenshots/styles.jpg" width="40%" alt="Styles tab with film look thumbnails">
  <img src="docs/screenshots/transform.jpg" width="40%" alt="Transform tab with crop and aspect ratio">
</p>

### Sound

The **Audio** panel has four tabs:

| Tab | What it does |
|---|---|
| **Adjust** | Volume and **voice cleanup**, which removes background noise from speech (DeepFilterNet) |
| **Dynamics** | Compressor, **Normalize** to a loudness target (−14 LUFS for YouTube, −16 for podcasts, −23 for broadcast) and a limiter, with live meters and a Bypass to compare |
| **EQ** | A point equalizer like GarageBand's, with presets for voices, hum, wind and more |
| **Fades** | Sound fade in and fade out, independent of the picture |

<p align="center">
  <img src="docs/screenshots/dynamics.jpg" width="40%" alt="Dynamics tab with compressor, Normalize and limiter">
  <img src="docs/screenshots/eq.jpg" width="40%" alt="The point equalizer with the Voice clarity preset">
</p>

### Export

Export (⌘E) to **MP4** (H.264, ready for YouTube), **MP3** or **WAV**: the whole timeline or just the selected clips, from 720p up to 4K, at the source frame rate or a fixed one, with Apple's hardware encoder or x264.

### Projects and settings

- **Home** shows all your projects with a thumbnail. Every project has its own file and saves automatically, along with where the playhead is, so it opens where you left off; the **⋯** menu on each card renames, duplicates or deletes it.
- **Settings** (⌘,) switches between **light, dark or system** appearance and lets you pick an **accent color** from eight presets or any hex code. The default is Lavender, the light purple of the app icon.

![Home with project cards](docs/screenshots/home.jpg)

<p align="center">
  <img src="docs/screenshots/settings.jpg" width="46%" alt="Settings with appearance and accent color">
</p>

## Keyboard shortcuts and tips

The same list is in the app: open the MiniCut icon at the bottom right and choose **? Shortcuts**.

![The Help window in MiniCut](docs/screenshots/help.jpg)

Jump to: [Project](#project) · [Playback](#playback) · [Cut & trim](#cut--trim) · [Select](#select) · [Media](#media) · [Tracks & text](#tracks--text) · [Volume points](#volume-points) · [Picture](#picture-1) · [Sound](#sound-1) · [Controls](#controls)

### Project

The MiniCut icon at the bottom right opens the control pad: Home, New, Open, Save, Export, Shortcuts, Undo, Redo and Settings. Every button's tooltip shows its key.

| Keys | What it does |
|---|---|
| ⌘N | New project (the previous session is kept as a recovery file) |
| ⌘O | Open a project |
| ⌘S / ⇧⌘S | Save / save as |
| ⌘I | Import video, images or sound |
| ⌘E | Export video or audio |
| ⌘Z / ⇧⌘Z | Undo / redo |
| ⌘, | Settings: light, dark or system appearance, and the accent color |
| Click the project name | Rename it (Enter keeps, Escape cancels) |
| Double-click the title bar | Zoom the window |
| Escape | Close this window, the control pad or Home |

**Tips**

- Home lists your recent projects with a thumbnail, length and clip count. Click a card to open it.
- Export renders from the original files, not the proxies, so it is sharper than the preview.

### Playback

The playhead stays in the middle of the timeline and the footage moves beneath it. The buttons under the preview step, jump and play.

| Keys | What it does |
|---|---|
| Space | Play / pause (at the very end, it plays the last 3 seconds; Home goes to the start) |
| Click the preview | Play / pause |
| ← / → | One frame; hold the key to keep going |
| ⌘← / ⌘→ | Ten frames |
| ⇧← / ⇧→ | One second |
| ↑ | Start of this segment, or the previous one when already there |
| ↓ | Start of the next segment |
| ⌘↑ / ⌘↓ | Start / end of the timeline |
| Home / End | Start / end of the timeline |
| Click the timeline | Seek there; if it was playing, it keeps playing from there |
| Scroll the timeline | Move it beneath the playhead, from the main track or any lane above or below it; playing pauses while you scroll and carries on when you stop |
| Escape | Stop playback |

**Tips**

- Frame steps pause playback so you land on an exact frame; jumps to a segment keep playing.
- Hold the back or forward button under the preview to keep stepping ten frames at a time.

### Cut & trim

Every deletion ripples: the clips after it move up to close the gap, and titles, top-track pictures, music and volume points after it move with them. Adding clips in the middle, trimming, changing a clip's speed, or dragging clips to another cut moves them all the same way. Splits keep the clip's effects, and each part can then be adjusted on its own.

| Keys | What it does |
|---|---|
| S | Split at the playhead |
| ⌘ click | Split where you click |
| ⌘ drag | Split at both edges of the box |
| C | Cut at the playhead and remove the segment before it |
| X | Cut at the playhead and remove the segment after it |
| ⌥ click | Remove the clicked clip's part before that point |
| ⌥ drag | Remove the boxed time across all clips |
| Delete | Remove the selected clips and close the gaps |
| Drag a bottom corner | Trim, or drag outward to restore footage |
| Drag a selected clip | Move it, and any other selected clips, to another cut; titles, music and top-track items over them go along |
| F | Hold the frame at the playhead for 1.5 s |
| ⌘C / ⌘X / ⌘V | Copy, cut and paste the selected clips, or a selected text, top or music item, at the playhead |
| Escape | Cancel a trim while dragging |

**Tips**

- The small triangle appears when the pointer is near a clip's lower left or right corner. That is where trims start.
- A still made with F is a clip like any other: trim its corners to change how long it holds.
- If you hold ⌘ and ⌥ together, ⌥ wins.

### Select

The Video and Audio panels change every selected clip at once. A dash marks a value that differs between them.

| Keys | What it does |
|---|---|
| Click | Select a clip |
| Drag | Select every clip the box touches |
| ⇧ click | Add or remove a clip |
| ⇧ drag | Add the boxed clips to the selection |
| ⌘A | Select all clips |

**Tips**

- ⇧ selects so that ⌘ stays free for splitting.
- Apply to all (two ticks) at the bottom of a panel copies the current tab's settings to every clip in one undo step. Copy style (two sheets) and Paste style (a clipboard) beside it copy one clip's settings and paste the current tab's part onto the selected clips. Hover a symbol for what it does.

### Media

The library lists everything you import. Nothing goes onto the timeline until you place it. The button at the bottom right widens the library into a grid, and narrows it again. The icon beside the title folds the library to a thin strip; click the strip's icon to open it.

| Keys | What it does |
|---|---|
| + beside Media | Import (or drop files onto the window) |
| Folder beside Media · ⇧⌘I | Import everything in a folder and its subfolders |
| Click | Select an item |
| ⌘-click · ⇧-click | Add an item, or a run of items, to the selection |
| Drag across empty space | Select every item the box touches |
| Drag onto the timeline | Place it: at the nearest cut on the main track, where you drop it on the others. Several selected items go onto the main track one after another |
| Double-click | Add it at the end of the main track |
| Arrow button | Choose a track and where to add it |
| Double-click a name · Return | Rename the item |
| Delete · right-click | Delete the selected items, and the clips made from them (⌘Z brings them back) |
| Button at the bottom right | Widen or narrow the library |
| Icon beside the title | Fold the library to a strip; the strip's icon opens it again |
| Search field | Show only items whose names contain every word typed (Escape or × clears it) |
| All · Video · Image · Audio | Filter the list |

**Tips**

- An image becomes a 2-second still. Drag its corners to change its length.
- A sound file on the main track plays over a black picture; on the music track it plays under your clips.

### Tracks & text

The type, stacked-frame and waveform icons beside the timeline open the text, top (B-roll) and music tracks. Their items move and trim like clips.

| Keys | What it does |
|---|---|
| Double-click a lane | Add an item there |
| Double-click an item | Edit it |
| Click | Select an item |
| ⇧-click | Add an item to the selection, or take it out |
| Drag across empty lane space | Select every item the box touches (with ⇧, add them) |
| Drag the middle | Move it between its neighbours; several selected items move together, keeping their spacing |
| Drag the right end | Trim, or drag out to lengthen and push later items along |
| Drag the left end | Trim the start, or drag left to fill empty space first |
| D | Split the selected item at the playhead |
| Delete | Remove the selected items |
| Escape | Cancel a move or trim while dragging |
| Drag text on the preview | Position a title |

**Tips**

- The green corner triangle shows which end a drag will trim.
- Lengthening never overlaps: later items on the track move right to make room.
- With several titles selected, changes to their look in the Text panel go to all of them; each keeps its own words and timing.
- Top-track footage covers the picture while the main sound keeps playing.
- With a top-track or music item selected, the Video and Audio panels edit that item.

### Volume points

Gain automation draws a line over each audio lane. Points on it raise or lower the volume over time, in playback and export, even when the line is hidden.

| Keys | What it does |
|---|---|
| A | Show / hide volume lines |
| H | Add a point at the pointer, or at the playhead |
| Drag a point | Change its time and gain |
| Drag a line | Carve a dip (or a bump, dragging up) |
| ⇧ drag a line | Move both of its points up or down together |
| Right-click a point | Remove it |
| ⌘⌥ drag audio | Add a point at each end |

**Tips**

- To duck music under speech, ⌘⌥ drag across the music lane, then drag the line between the points down.
- Dragging the flat floor of a dip moves the whole dip.

### Picture

The Video panel has Adjust, Styles, Color, Transform, Stabilize and Transitions. Turn on Edit on preview in Transform to work on the picture directly.

| Keys | What it does |
|---|---|
| Drag inside the frame | Move the picture |
| Drag a corner dot | Resize |
| Drag the round handle | Rotate (snaps to 0°, ±90° and 180°) |
| Drag a side bar | Crop that side |
| Drag a color wheel | Tint toward that color |
| Double-click a wheel | Reset it |
| Shape button under the preview | Frame: Original, 16:9, 4:3, 1:1, 9:16 or 4:5 |

**Tips**

- The frame shape applies to the preview and the export. Clips of another shape get black bars until you Fill them.
- Fill zooms a picture until it covers the frame, such as a 16:9 video in a 9:16 frame.
- Styles thumbnails preview each look on a frame from the selected clip.

### Sound

The Audio panel has Adjust (volume and voice cleanup), Dynamics, EQ and Fades. Each Dynamics stage and the EQ has a light: click it to hear the clip without that stage.

| Keys | What it does |
|---|---|
| ⌘ click the EQ | Add a point (up to eight) |
| Drag a point | Frequency left and right, gain up and down |
| ⌥ drag a point | Narrower up, wider down, flat top to the right |
| Drag an end point down | A shelf, or below the graph a cut |
| Double-click a point | Remove it, or flatten an end point |
| Bypass | Hear the sound without compressor, normalize and limiter |

**Tips**

- Presets are starting points for speech: pick one, then adjust its points.
- Normalize −14 LUFS suits YouTube; −16 LUFS suits podcasts.

### Controls

Sliders, numbers and icons work the same in every panel.

| Keys | What it does |
|---|---|
| Click a number | Type a value |
| Drag a number | Fine-tune it |
| Double-click a slider | Reset its value |
| Double-click a row's icon | Reset that adjustment |

**Tips**

- A slider moved from its default fills its line in green, so you can see what you have changed at a glance.
- Each adjustment gesture is one undo step.

## Good to know

- **Proxies and external drives.** On import MiniCut makes a small 720p proxy for editing, kept in `~/Library/Caches/MiniCut`. Your originals are never changed. If a drive is disconnected you can keep editing with the proxies; reconnect it before exporting (or relink a moved file with the offline icon).
- **Projects.** `.minicut` files store your edit, not the media. Projects you haven't saved elsewhere live in `~/Library/Application Support/MiniCut/Projects`. Undo history lasts for the session.
- **Formats.** Import most video, JPEG/PNG/HEIC/WebP/TIFF/GIF images and WAV/MP3/M4A/AAC/FLAC/AIFF/OGG/Opus audio. HDR video (HLG from iPhones and Android phones, or HDR10/PQ) is tone-mapped to standard Rec.709 for editing and export.
- **Color.** The preview is color-managed like QuickTime and Safari, and exports use the standard Rec.709 tags YouTube expects.

## Build from source

You need [Rust](https://www.rust-lang.org) and FFmpeg:

```sh
brew install rust ffmpeg
git clone https://github.com/pandaguin/MiniCut.git
cd MiniCut
./scripts/build.sh
```

The app is written to `dist/MiniCut.app`. Double-clicking **Launch.command** builds and opens it too. Run the tests with `cargo test`.

How the playback, rendering, audio processing and export work, project format versions, every test, and the code layout are described in [docs/TECHNICAL.md](docs/TECHNICAL.md).

## Credits

MiniCut is built with [egui](https://github.com/emilk/egui) and [FFmpeg](https://ffmpeg.org). Voice cleanup uses [DeepFilterNet](https://github.com/Rikorose/DeepFilterNet); the bundled film looks are from the DAEDAL Film & Mono pack. See [resources/THIRD_PARTY.md](resources/THIRD_PARTY.md) for their licenses.
