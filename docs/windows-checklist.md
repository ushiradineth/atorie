# Windows checklist

What is still unproven on Windows, in the order to do it. The first part is the open OBS checks from
[mope-v1, unit 3](plans/mope-v1.md). The rest are the voice checks from
[voice.md, section 8](plans/voice.md), which need a Windows PC.

**Riot games:** do not test tracking, and do not run voice, in Valorant or League of Legends. Whether
any of that is allowed is the owner's decision, after asking Riot support.

Each step is tagged:

- **[PC]** a person at the Windows PC. Only a person can do it, or it changes the machine in a way that should
  be watched.
- **[SSH]** a script can do it over SSH, through the tunnel used for the earlier Windows tests. The script must
  print PASS or FAIL and exit non-zero on FAIL. No such script exists yet. Where a step has both parts, the
  script does the measurable part and the person does the rest.

Before any step: the PC is on and logged in, `mope-windows.zip` is unzipped on it, and `mope.exe` is running
in the desktop session.

## 1. Open from the OBS test

1. **[PC] Panel as an OBS Custom Browser Dock.** View > Docks > Custom Browser Docks, then the panel address.
   Check that the panel loads and a change in it shows on the overlay with no reload. Check it at about 300
   px wide. *Record:* pass or fail, and the OBS version.
2. **[PC] Exported HTML as a Local File source.** Panel > Export file, then close `mope.exe`. In OBS add a
   Browser source, tick Local file, choose the file. The character should animate with no server running.
   *SSH part:* a script fetches `/export?token=...` and checks that no `src=` or `href=` attribute starts with
   `http` and that `fonts.googleapis.com` does not appear. Three.js may contain namespace strings, so `http`
   on its own is not a failure. *Record:* pass or fail.
3. **[PC] Copy OBS URL inside OBS.** Panel > Copy OBS URL, then paste it into a new Browser source in OBS. The
   overlay connects, and a scene change in the panel reaches it. *Record:* pass or fail.
4. **[PC] OBS restart.** Restart OBS. The same Browser source and dock still work with no change to the URL.
   *SSH part:* before and after, a script reads the token in `%APPDATA%\mope\settings.json` and checks that it
   has not changed. *Record:* pass or fail.

## 2. Voice, with a person at the PC

These are from voice.md section 8, "Only a person at the PC can check". Turn voice on in the panel first, with
headphones off so that the speakers are heard too, and use the microphone the streamer normally uses.

5. **[PC] Unplug the microphone while voice is on.** The panel shows a plain message for `lost`, the mouth
   closes and the mood goes neutral. Plug it back in: voice comes back without restarting `mope.exe`.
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
    show `mope-voice.exe` at 20% of one core or less, and the game should not stutter. *SSH part:* see
    section 3, item 20. *Record:* the CPU figure, and whether the game stuttered.
11. **[PC] Lip sync by eye.** Record an OBS clip of you talking with the overlay. Check the mouth against the
    voice frame by frame: does it lead, lag, or match? *Record:* a rough delay in ms, or "matches".
12. **[PC] Anti-cheat.** With a game that runs anti-cheat, check whether the game objects to `mope-voice.exe`
    running. Not a Riot game unless the owner has decided. *Record:* what the game or anti-cheat says.
13. **[PC] Emotion file, following the README steps.** Download the file, check its SHA-256 in PowerShell, rename
    it and put it beside `mope.exe`. Turn on mood from voice and check that the panel shows the mode as `model`,
    and that a clearly happy or angry tone changes the mood. *Record:* the mode shown, and what changed.

## 3. Voice, checks a script can run over SSH

14. **[SSH] Unzipped files match the build.** Unzip `mope-windows.zip` into a new folder. The list of files
    matches the listing from `scripts/package.sh`, and the SHA-256 of each `.exe` matches `dist/mope/`.
    *Pass:* every file and hash matches.
15. **[SSH] Microphone list and no stream.** Run `mope-voice.exe --list`. It prints one `mics` line and exits
    with code 0. It must not open a stream: check that the process exits at once. *Pass:* one line, exit 0.
16. **[SSH] WAV in, real output out.** Copy a 16 kHz mono WAV to the PC: speech, then about 2 seconds of
    silence, as the end-to-end test builds it. Run `mope-voice.exe --wav <file>` once without `--model`
    (basic mode), and once with `--model <path>` if the owner has put the emotion file on the PC. Check that
    `ready` arrives, `mouth` lines open during the speech and close in the silence, and no `fault` other than
    `none` appears. *Pass:* the same pattern as the speech and silence windows in `tests/end-to-end.test.mjs`.
17. **[SSH] Stops when stdin closes.** Start `mope-voice.exe --wav <file>` with stdin piped, close stdin, and
    time its exit. *Pass:* exit within 500 ms.
18. **[SSH] Voice off leaves nothing running.** Start `mope.exe`, connect a WebSocket to
    `/ws?role=panel&token=...` with the exact Origin, send `{"t":"voice","on":true}` and then
    `{"t":"voice","on":false}`.
    Check that `mope-voice.exe` is gone before `state` says `voice:false`. *Pass:* no `mope-voice.exe` process
    after `voice:false`.
19. **[SSH] Killing `mope.exe` leaves no children.** With voice on, force-close `mope.exe` (taskkill /F). Check
    that `mope-voice.exe` and `mope-input.exe` both exit within 2 seconds. *Pass:* neither process remains.
20. **[SSH] Memory and CPU of the voice program.** Run the WAV from item 16 in real time, with the emotion file,
    while sampling `Get-Process mope-voice` every second. *Record:* average CPU as a share of one core (target:
    20% or less), and peak working set (about 325 MB was measured on a Mac).
21. **[SSH] Snapshot on connect.** With voice on and off, connect a panel-role socket and an overlay-role socket.
    Check the frames and their order against the table in `docs/SPEC.md`, "What mope resends". *Pass:* exact order.

## 4. Open from the input program (unit 4)

These are not voice checks, but they are still open. Each one with a game needs the owner's decision first.

22. **[SSH] Notepad.** Focus Notepad and send keys with the keyboard listener on. Use `keybd_event` with
    `KEYEVENTF_SCANCODE`: `SendKeys` does not send scan codes. *Pass:* letters become the block ids in
    `docs/blocks.json`, and the mouse moves show.
23. **[PC] Minecraft.** Keyboard and mouse both on, then keyboard only, then mouse only. Check that each switch
    does what it says. *Record:* pass or fail for each.
24. **[PC] Session lock and device removal.** Lock the desktop with the tracking on: the overlay lets go of all
    keys. Unplug the keyboard: the same. This locks the user's desktop, so the person does it.
25. **[PC] Game as administrator.** Run a game as administrator with tracking on. Check whether the keys reach
    Mope. If they do not, say so: Mope does not ask for elevation.
