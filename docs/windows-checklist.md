# Windows checklist

What is still unproven on Windows, in the order to do it. Each finished item is marked with its date and
result. The OBS checks come from [atorie-v1, unit 3](plans/atorie-v1.md). The voice checks come from
[voice.md, section 8](plans/voice.md), which need a Windows PC.

Results so far are from Windows 11 with OBS 33.0.3, on 2026-12-28. They were measured before the app was
renamed; program names are written as they are now. The first start of the renamed `atorie.exe` was tried on
Windows 11 on 2026-12-29; the other checks on the renamed programs are untested on Windows.

**Riot games:** do not test tracking, and do not run voice, in Valorant or League of Legends. Whether
any of that is allowed is the owner's decision, after asking Riot support.

Each step is tagged:

- **[PC]** a person at the Windows PC. Only a person can do it, or it changes the machine in a way that should
  be watched.
- **[SSH]** a script can do it over SSH, through the tunnel used for the Windows tests. The script must
  print PASS or FAIL and exit non-zero on FAIL. Where a step has both parts, the script does the measurable
  part and the person does the rest.

Before any step: the PC is on and logged in, `atorie-windows.zip` is unzipped on it, and `atorie.exe` is running
in the logged-in desktop session. For scripts, start it there with a one-off scheduled task, hidden with
wscript. That matches real use. OBS draws a Browser source only while its scene is showing.

## Before anything else: the first start after the rename

**Partly, 2026-12-29.** On Windows 11, a script in the logged-in desktop session started `atorie.exe` once
beside real settings from the old version, then closed it. It copied the token, microphone choice, look and
presets; there were no saved presets, and no saved calibration. The old settings file was unchanged, the
address already saved in OBS was still right, and the overlay page answered. Only the first start copies the
old settings.

**Still open:** OBS connecting to the renamed program, the panel, a saved calibration or real presets being
carried over, and tracking and voice in the renamed programs.

1. **[PC] Start `atorie.exe` beside the real old settings.** The old settings folder is the one named in the
   README's "Formerly" line. Close the old program. Before the first start of `atorie.exe`, note the token in the
   old `settings.json` and its `Get-FileHash`. Then start `atorie.exe`. *Pass:* it prints the same token; the
   panel still says a calibration is saved, and has your presets and microphone; the Browser Source and dock
   already in OBS connect with no change to their addresses; the old `settings.json` has the same hash as
   before. *Record:* pass or fail for each.

## First: live speech through the real microphone

**Open. Do this before item 5.** On 2026-12-28 voice found the real microphone and opened it, but it reported
`silent` the whole time. Windows' own meter also read exactly zero while other programs had the microphone
open. Volume was at full, Windows had no mute, and access was allowed. So the microphone was most likely muted
on the device.

1. **[PC] Unmute the microphone on the device, then check it.** Use the device's own mute switch or driver
   control, and check that Windows' meter moves while you speak.
2. **[PC] Speak with voice on.** Use the microphone the streamer normally uses, and headphones on. Check that
   the panel's Level meter moves, and that the mouth opens in the overlay for each phrase and closes in each
   pause. *Record:* what the panel showed, the mouth against your speech, and whether the mood reacted.

## 1. Open from the OBS test

1. **[PC] Panel as an OBS Custom Browser Dock.** View > Docks > Custom Browser Docks, then the panel address.
   Check that the panel loads and a change in it shows on the overlay with no reload. Check it at about 300
   px wide. *Record:* pass or fail, and the OBS version.
2. **[PC] Exported HTML as a Local File source.** Panel > Export file, then close `atorie.exe`. In OBS add a
   Browser source, tick Local file, choose the file. The character should animate with no server running.
   *SSH part:* a script fetches `/export?token=...` and checks that no `src=` or `href=` attribute starts with
   `http` and that `fonts.googleapis.com` does not appear. Three.js may contain namespace strings, so `http`
   on its own is not a failure. *Record:* pass or fail.
   - **Done 2026-12-28: PASS.** The character animated as a Local File source in OBS with the server closed.
     The file has no external `src` or `href` and no Google Fonts.
3. **[PC] Copy OBS URL inside OBS.** Panel > Copy OBS URL, then paste it into a new Browser source in OBS. The
   overlay connects, and a scene change in the panel reaches it. *Record:* pass or fail.
4. **[PC] OBS restart.** Restart OBS. The same Browser source and dock still work with no change to the URL.
   *SSH part:* before and after, a script reads the token in `%APPDATA%\atorie\config\settings.json` and checks that it
   has not changed. *Record:* pass or fail.

Done earlier, before the voice work (on 2026-12-28): the overlay shows as a Browser source and is see-through.
Live changes and colours show at once, and OBS's Browser source connects with the token in the URL.

## 2. Voice, with a person at the PC

These are from voice.md section 8, "Only a person at the PC can check". Turn voice on in the panel first, with
headphones off so that the speakers are heard too, and use the microphone the streamer normally uses.

5. **[PC] Unplug the microphone while voice is on.** The panel shows a plain message for `lost`, the mouth
   closes and the mood goes neutral. Plug it back in: voice comes back without restarting `atorie.exe`.
   *Record:* the message text, and whether it recovered.
6. **[PC] Change the default microphone in Windows while voice is on.** Record whether voice follows the new
   default, and what the panel shows. Choosing a mic in the panel restarts voice, which is the reliable way to
   switch. *Record:* what happened.
7. **[PC] OBS and Discord sharing the microphone.** With OBS (microphone source) and Discord both using it,
   voice still hears speech, and OBS and Discord still hear the microphone. *Record:* pass or fail for each.
8. **[PC] Exclusive mode.** Put another program on the same microphone in exclusive mode. Voice shows `busy` in
   plain words and retries. When the other program lets go, voice recovers. *Record:* the message, and recovery.
9. **[PC] Blocked microphone access.** Settings > Privacy & security > Microphone: turn off access for desktop
   apps. Voice shows `denied` in plain words. Turn it back on: voice recovers. *Record:* the message, and recovery.
10. **[PC] CPU next to a game.** With a game under load and voice on, speak for a minute. Task Manager should
    show `atorie-voice.exe` at 20% of one core or less, and the game should not stutter. *SSH part:* see
    section 3, item 20. *Record:* the CPU figure, and whether the game stuttered.
11. **[PC] Lip sync by eye.** Record an OBS clip of you talking with the overlay. Check the mouth against the
    voice frame by frame: does it lead, lag, or match? *Record:* a rough delay in ms, or "matches".
12. **[PC] Anti-cheat.** With a game that runs anti-cheat, check whether the game objects to `atorie-voice.exe`
    running. Not a Riot game unless the owner has decided. *Record:* what the game or anti-cheat says.
13. **[PC] Emotion file, following the README steps.** Download the file, check its SHA-256 in PowerShell, rename
    it and put it beside `atorie.exe`. Turn on mood from voice and check that the panel shows the mode as `model`,
    and that a clearly happy or angry tone changes the mood. *Record:* the mode shown, and what changed.
    - **Partly, 2026-12-28.** The model loaded with no fault in item 16. The panel check and the tone test are
      still open.

## 3. Voice, checks a script can run over SSH

14. **[SSH] Unzipped files match the build.** Unzip `atorie-windows.zip` into a new folder. The list of files
    matches the listing from `scripts/package.sh`, and the SHA-256 of each `.exe` matches `dist/atorie/`.
    *Pass:* every file and hash matches.
    - **Done 2026-12-28: PASS.** Zip contents and the SHA-256 of all three programs match.
15. **[SSH] Microphone list and no stream.** Run `atorie-voice.exe --list`. It prints one `mics` line and exits
    with code 0. It must not open a stream: check that the process exits at once. *Pass:* one line, exit 0.
    - **Done 2026-12-28: PASS.** `--list` exits 0.
16. **[SSH] WAV in, real output out.** Copy a 16 kHz mono WAV to the PC: speech, then about 2 seconds of
    silence, as the end-to-end test builds it. Run `atorie-voice.exe --wav <file>` once without `--model`
    (basic mode), and once with `--model <path>` if the owner has put the emotion file on the PC. Check that
    `ready` arrives, `mouth` lines open during the speech and close in the silence, and no `fault` other than
    `none` appears. *Pass:* the same pattern as the speech and silence windows in `tests/end-to-end.test.mjs`.
    - **Done 2026-12-28: PASS.** Basic mode: the mouth opened in every phrase and closed in every pause. Model
      mode: `ready` with the model, and no fault.
17. **[SSH] Stops when stdin closes.** Start `atorie-voice.exe --wav <file>` with stdin piped, close stdin, and
    time its exit. *Pass:* exit within 500 ms.
    - **Done 2026-12-28: PASS.** It exited 4 to 20 ms after stdin closed.
18. **[SSH] Voice off leaves nothing running.** Start `atorie.exe`, connect a WebSocket to
    `/ws?role=panel&token=...` with the exact Origin, send `{"t":"voice","on":true}` and then
    `{"t":"voice","on":false}`.
    Check that `atorie-voice.exe` is gone before `state` says `voice:false`. *Pass:* no `atorie-voice.exe` process
    after `voice:false`.
    - **Done 2026-12-28: PASS.** Voice off took about 43 ms. No voice program was left, checked in the
      process list after the run.
19. **[SSH] Killing `atorie.exe` leaves no children.** With voice on, force-close `atorie.exe` (taskkill /F). Check
    that `atorie-voice.exe` and `atorie-input.exe` both exit within 2 seconds. *Pass:* neither process remains.
    - **Open.** Not run.
20. **[SSH] Memory and CPU of the voice program.** Run the WAV from item 16 in real time, with the emotion file,
    while sampling `Get-Process atorie-voice` every second. *Record:* average CPU as a share of one core (target:
    20% or less), and peak working set.
    - **Done 2026-12-28: PASS.** With the emotion file: peak 509 MB, and 18.6% of one core. Without it: peak
      16 to 21 MB, and 2 to 5% of one core. Measured on a recorded speech file played in real time. (The Mac
      figure was about 325 MB, so do not use it for Windows.)
21. **[SSH] Snapshot on connect.** With voice on and off, connect a panel-role socket and an overlay-role socket.
    Check the frames and their order against the table in `docs/SPEC.md`, "What atorie resends". *Pass:* exact order.
    - **Open.** Not run.

## 4. Open from the input program (unit 4)

These are not voice checks, but they are still open. Each one with a game needs the owner's decision first.

22. **[SSH] Notepad.** Focus Notepad and send keys with the keyboard listener on. Use `keybd_event` with
    `KEYEVENTF_SCANCODE`: `SendKeys` does not send scan codes. *Pass:* letters become the block ids in
    `docs/blocks.json`, and the mouse moves show.
23. **[PC] Minecraft.** Keyboard and mouse both on, then keyboard only, then mouse only. Check that each switch
    does what it says. *Record:* pass or fail for each.
24. **[PC] Session lock and device removal.** Lock the desktop with the tracking on: the overlay lets go of all
    keys. Unplug the keyboard: the same. This locks the desktop, so a person does it.
25. **[PC] Game as administrator.** Run a game as administrator with tracking on. Check whether the keys reach
    Atorie. If they do not, say so: Atorie does not ask for elevation.
