#!/usr/bin/env bash
# Builds the Windows download for the streamer, and checks the programs before anything is packaged.
#
#   scripts/package.sh                 builds dist/atorie-windows.zip, and the same files unzipped in dist/atorie/
#   scripts/package.sh <model file>    also checks the file's SHA-256 and copies it into dist/atorie/ for the
#                                      owner's own use. The model never goes into the zip: its licence is not
#                                      ours to redistribute, so the streamer downloads it (see README.md).
#
# Every run rebuilds dist/atorie/ from scratch. That deletes any model copied there earlier, so a run without
# a model path removes it: pass the model path again to put it back.
# Needs the nix development shell (cargo, the mingw binutils, node, zip, unzip).
# Sourcing this file defines the functions without running anything, so check_imports can be used alone.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
app_dir="$repo_root/app"
target_dir="$app_dir/target/windows"
release="$target_dir/x86_64-pc-windows-gnu/release"
dist="$repo_root/dist"
pack="$dist/atorie"
zip_path="$dist/atorie-windows.zip"
objdump="${OBJDUMP:-x86_64-w64-mingw32-objdump}"

model_name="sensevoice-small.int8.onnx"
model_sha256="c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51"

# The six input APIs in docs/plans/atorie-v1.md. atorie.exe and atorie-voice.exe must import none of them.
input_apis=(RegisterRawInputDevices GetRawInputData SetWindowsHookEx GetAsyncKeyState GetKeyboardState RegisterHotKey)
# Audio: the DLLs and function prefixes behind WASAPI, waveIn/waveOut, DirectSound and Media Foundation.
# atorie.exe and atorie-input.exe must import none of them. atorie-voice.exe is the audio program.
audio_dlls=(winmm.dll dsound.dll mmdevapi.dll avrt.dll audioses.dll msacm32.dll mfplat.dll mfreadwrite.dll)
audio_prefixes=(xaudio2_ waveIn waveOut mciSendString PlaySound AvSetMmThreadCharacteristics AvRevertMmThreadCharacteristics DirectSoundCreate)
# DLLs that come with Windows. Anything else (a mingw or MSVC runtime, onnxruntime.dll) fails the check.
# api-ms-win-* and ext-ms-* are Windows API sets and are always allowed.
windows_dlls=(kernel32.dll user32.dll advapi32.dll ws2_32.dll ntdll.dll msvcrt.dll ucrtbase.dll userenv.dll
  bcrypt.dll bcryptprimitives.dll crypt32.dll secur32.dll iphlpapi.dll gdi32.dll shell32.dll shlwapi.dll
  ole32.dll oleaut32.dll combase.dll rpcrt4.dll propsys.dll wtsapi32.dll winmm.dll dsound.dll mmdevapi.dll
  avrt.dll audioses.dll msacm32.dll mfplat.dll mfreadwrite.dll)

fail() {
  echo "package: $*" >&2
  exit 1
}

contains() { # contains <needle> <items...>
  local needle="$1" item
  shift
  for item in "$@"; do
    [ "$item" = "$needle" ] && return 0
  done
  return 1
}

# One line per DLL ("DLL<TAB>name") and per imported function ("SYM<TAB>dll<TAB>name").
# A delay-load table or an import without a readable name prints a "BAD" line, which fails the check.
imports_of() {
  "$objdump" -p "$1" | tr -d '\r' | awk '
    /^Entry d / && $3 != "0000000000000000" { print "BAD\tdelay-load import table" }
    /^The Import Tables/ { table = 1; next }
    /DLL Name:/ { dll = tolower($NF); if (table) print "DLL\t" dll; next }
    table && /^\t[0-9a-f]+[ \t]/ {
      name = $NF
      if (name ~ /^[A-Za-z_][A-Za-z0-9_]*$/) print "SYM\t" dll "\t" name
      else print "BAD\tunnamed import from " dll
    }
  '
}

# check_imports <exe> <input APIs banned: yes|no> <audio APIs banned: yes|no>
# Prints what it found. Returns the number of problems.
check_imports() {
  local exe="$1" no_input="$2" no_audio="$3" name kind a b problems=0 functions=0
  local -a dlls=()
  dlls=()
  local input_found="" audio_found="" listing
  name="$(basename "$exe")"
  listing="$(imports_of "$exe")" || { echo "  FAIL $name: could not read its import table"; return 1; }
  while IFS=$'\t' read -r kind a b; do
    case "$kind" in
      DLL)
        dlls+=("$a")
        if [[ "$a" != api-ms-win-* && "$a" != ext-ms-* ]] && ! contains "$a" "${windows_dlls[@]}"; then
          echo "  FAIL $name: imports $a, which is not a Windows DLL"
          problems=$((problems + 1))
        fi
        if [ "$no_audio" = yes ] && contains "$a" "${audio_dlls[@]}"; then
          echo "  FAIL $name: imports the audio DLL $a"
          problems=$((problems + 1))
        fi
        ;;
      SYM)
        functions=$((functions + 1))
        if [ "$no_input" = yes ]; then
          for api in "${input_apis[@]}"; do
            if [[ "$b" == "$api"* ]]; then
              input_found="$input_found $b"
              echo "  FAIL $name: imports the input API $b"
              problems=$((problems + 1))
            fi
          done
        fi
        if [ "$no_audio" = yes ]; then
          for prefix in "${audio_prefixes[@]}"; do
            if [[ "$b" == "$prefix"* ]]; then
              audio_found="$audio_found $b"
              echo "  FAIL $name: imports the audio API $b"
              problems=$((problems + 1))
            fi
          done
        fi
        ;;
      BAD)
        echo "  FAIL $name: $a${b:+ $b}"
        problems=$((problems + 1))
        ;;
    esac
  done <<<"$listing"
  if [ "${#dlls[@]}" -eq 0 ]; then
    echo "  FAIL $name: no import table found"
    problems=$((problems + 1))
  fi
  # Some DLLs are listed by two import tables; show each once.
  local -a unique=()
  local d u seen
  for d in ${dlls[@]+"${dlls[@]}"}; do
    seen=no
    for u in ${unique[@]+"${unique[@]}"}; do [ "$u" = "$d" ] && seen=yes; done
    [ "$seen" = yes ] || unique+=("$d")
  done
  local dll_list="none"
  if [ "${#unique[@]}" -gt 0 ]; then dll_list="${unique[*]}"; fi
  echo "$name: $functions imported functions from ${#unique[@]} DLLs: $dll_list"
  [ "$no_input" = yes ] && echo "  input APIs banned, found: ${input_found:- none}"
  [ "$no_audio" = yes ] && echo "  audio APIs banned, found: ${audio_found:- none}"
  return "$problems"
}

check_all_imports() {
  local dir="$1" total=0 status
  status=0; check_imports "$dir/atorie.exe" yes yes || status=$?; total=$((total + status))
  status=0; check_imports "$dir/atorie-input.exe" no yes || status=$?; total=$((total + status))
  status=0; check_imports "$dir/atorie-voice.exe" yes no || status=$?; total=$((total + status))
  [ "$total" -eq 0 ] || fail "$total import check problem(s); nothing was packaged"
  echo "import checks: PASS"
}

# Writes THIRD-PARTY-RUST.txt from `cargo metadata` for the Windows target: every crate, its licence
# expression and the licence files it ships, with each distinct licence text printed once.
third_party_rust() {
  local out="$1" meta
  meta="$(mktemp "${TMPDIR:-/tmp}/atorie-meta.XXXXXX")"
  (cd "$app_dir" && cargo metadata --format-version 1 --locked --filter-platform x86_64-pc-windows-gnu >"$meta") \
    || { rm -f "$meta"; fail "cargo metadata failed"; }
  node -e '
    const fs = require("fs"), path = require("path"), crypto = require("crypto");
    const meta = JSON.parse(fs.readFileSync(process.argv[1], "utf8"));
    const members = new Set(meta.workspace_members);
    const packages = meta.packages.filter(p => !members.has(p.id))
      .sort((a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version));
    const texts = new Map(), missing = [];
    const noFile = [];
    const lines = [
      "Third-party Rust crates in the Windows programs (atorie.exe, atorie-input.exe, atorie-voice.exe).",
      "Generated by scripts/package.sh from cargo metadata for x86_64-pc-windows-gnu, at the locked versions.",
      "",
      "## Crates",
    ];
    for (const p of packages) {
      const licence = p.license || (p.license_file ? `see ${p.license_file}` : "not stated");
      lines.push(`${p.name} ${p.version}: ${licence}${p.repository ? " (" + p.repository + ")" : ""}`);
      const dir = path.dirname(p.manifest_path);
      const files = fs.readdirSync(dir).filter(f => /^(LICEN[CS]E|COPYING|NOTICE)/i.test(f)).sort();
      if (files.length === 0) {
        missing.push(`${p.name} ${p.version}`);
        noFile.push(`${p.name} ${p.version}: ${licence}; authors: ${(p.authors || []).join("; ") || "not stated"}; repository: ${p.repository || "not stated"}`);
      }
      for (const f of files) {
        const text = fs.readFileSync(path.join(dir, f), "utf8");
        const key = crypto.createHash("sha256").update(text).digest("hex");
        if (!texts.has(key)) texts.set(key, { text, users: [], file: f });
        texts.get(key).users.push(`${p.name} ${p.version}`);
      }
    }
    lines.push("", "## Crates with no licence file in the package", "");
    lines.push(noFile.length ? noFile.join("\n") : "none");
    if (noFile.length) {
      lines.push("", "These packages do not include their licence text. Add the text from each repository above,");
      lines.push("with its copyright notice, before the download is published.");
    }
    lines.push("", "## Licence texts", "");
    for (const { text, users, file } of texts.values()) {
      lines.push(`---- ${file} (used by: ${users.join(", ")})`, "", text.trimEnd(), "");
    }
    fs.writeFileSync(process.argv[2], lines.join("\n") + "\n");
    console.log(`licences: ${packages.length} crates, ${texts.size} distinct licence texts, ${missing.length} without a licence file`);
  ' "$meta" "$out" || { rm -f "$meta"; fail "could not write the crate licence list"; }
  rm -f "$meta"
}

write_streamer_readme() {
  cat >"$1" <<'EOF'
ATORIE
======

Atorie puts Shu, a cartoon character, in your OBS scene. You control him from a panel inside OBS.
Keep the black window from atorie.exe open while you stream: closing it stops Atorie.


1. Start Atorie
---------------
Unzip this folder anywhere (for example Documents). Double-click atorie.exe.
A black window opens and prints two lines. You copy from them in step 2.
If it says the port is in use, another program has port 4747. Close that program, or open a
command prompt in this folder and run: atorie.exe --port 4748
Then use the two addresses it prints.


2. Add him to OBS
-----------------
a) Overlay: in OBS, Sources > + > Browser. Paste the address from the line that starts with
   "Overlay (OBS Browser Source):", without that label. Set Width 1920 and Height 1080.
   Leave Custom CSS empty. He is see-through, so anything behind him shows.

b) Panel: in OBS, View > Docks > Custom Browser Docks. Name it Atorie. Paste the address from the
   line that starts with "Panel (OBS Custom Browser Dock):", without that label. The panel docks
   in OBS and works at a narrow width.

c) Panel buttons: "Copy OBS URL" copies the overlay address. "Export file" saves one HTML file.
   In OBS, add that file as a Browser source and tick "Local file". The exported file works with
   Atorie closed, but it has no voice and no keyboard or mouse.


3. Voice (optional)
-------------------
In the panel, open Voice, turn it on and choose your microphone. Atorie opens the microphone only
while Voice is on, and Voice is off every time Atorie starts.

- Headphones are best. Speakers can move his mouth too.
- Calibration (optional, about 25 seconds): stay silent for 3 seconds, talk normally for 10 seconds.
  Then hold each vowel sound for its whole 2 seconds: the vowel in father, see, food, bed and go.
  A quick word fails the step, and that step repeats. "Reset calibration" goes back to the standard setting.
- Noise gate: quieter than this, the mouth stays shut.

Mood from voice needs one extra file, the emotion model:
  1. Download this file (about 239 MB):
     https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main/model.int8.onnx
  2. Check it. Its SHA-256 must be:
     c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51
     In PowerShell: Get-FileHash .\model.int8.onnx -Algorithm SHA256
  3. Rename it to sensevoice-small.int8.onnx and put it in this folder, next to atorie-voice.exe.
     Then turn Voice off and on in the panel.

Without that file, voice still moves his mouth, and his mood only changes between calm and
excited. Memory and CPU depend on the file. On Windows 11, with it, voice peaks at about 509 MB of
memory and uses about 19% of one CPU core while on. Without it, it peaks at 16 to 21 MB and uses 2 to 5%
of one core. Your PC may differ.


4. Limits
---------
- The mouth opens for speech. Typing and mouse clicks mostly leave it shut.
- Mood from voice mostly stays neutral. It reacts only to clear, strong emotion, and it is
  English only. Turn off "Voice sets mood" in the panel if you do not want your voice to change him.
- Game sound from speakers can move his mouth. Headphones fix that.
- README-full.md in this folder has the numbers behind these limits.


5. Privacy
----------
- Atorie does not record, store or send audio, speech or key presses. Only numbers, such as how
  open the mouth should be, reach the overlay.
- Keyboard and mouse tracking is off when Atorie starts. It runs only while its Keyboard or Mouse
  switch is on in the panel.
- Settings are kept in %APPDATA%\atorie. Atorie talks only to this PC (127.0.0.1).
- The overlay page loads one font from Google Fonts when OBS shows it. The exported file does not.


6. Games
--------
Keyboard and mouse tracking is the part an anti-cheat program may object to. Riot Games
(Valorant, League of Legends) use the Vanguard anti-cheat, and Riot has not said whether Atorie
is allowed there. For those games, use the exported file with Atorie closed. Atorie is not
"Vanguard safe", and nothing in it says so.


7. Other things to know
-----------------------
- The programs are not code-signed yet, so Windows may show an "unknown publisher" warning.
- Licences and attributions are in the licences folder.
EOF
}

stash=""      # a model set aside during a rebuild; global so the EXIT trap can see it
in_pack=no    # yes when the model being packaged was already inside dist/atorie

# Puts a model that was set aside back into dist/atorie. Runs on every exit path once it has been set aside.
restore_model() {
  if [ -n "${stash:-}" ] && [ -f "$stash" ]; then
    mkdir -p "$pack"
    mv "$stash" "$pack/$model_name"
    echo "kept the model at $pack/$model_name" >&2
  fi
  stash=""
}

main() {
  local model="${1:-}" status listing
  if [ -n "$model" ]; then
    [ -f "$model" ] || fail "model file not found: $model"
    model="$(cd "$(dirname "$model")" && pwd)/$(basename "$model")"
  fi
  cd "$repo_root"
  command -v "$objdump" >/dev/null 2>&1 || fail "$objdump not found; run this inside nix develop"
  command -v zip >/dev/null && command -v node >/dev/null || fail "zip and node are needed; run this inside nix develop"

  if [ -n "$model" ]; then
    local actual
    actual="$(shasum -a 256 "$model" | awk '{print $1}')"
    [ "$actual" = "$model_sha256" ] || fail "model SHA-256 is $actual, expected $model_sha256"
    echo "model: SHA-256 matches"
  fi

  echo "building the Windows programs"
  (cd "$app_dir" && CARGO_TARGET_DIR="$target_dir" cargo build --workspace --release --target x86_64-pc-windows-gnu --locked) \
    || fail "the Windows build failed"
  for exe in atorie.exe atorie-input.exe atorie-voice.exe; do
    [ -f "$release/$exe" ] || fail "missing $release/$exe"
  done

  check_all_imports "$release"

  # A model that already sits inside dist/atorie (the owner's copy from an earlier run) would be deleted by the
  # rebuild below. Move it into dist/ first, and put it back on every exit path.
  if [ -n "$model" ]; then
    mkdir -p "$dist"
    local dist_real pack_real model_real
    dist_real="$(cd "$dist" && pwd -P)"
    pack_real="$dist_real/atorie"
    model_real="$(node -e 'process.stdout.write(require("fs").realpathSync(process.argv[1]))' "$model")"
    case "$model_real" in
      "$pack_real"/*)
        stash="$dist_real/.model-keep.$$.onnx"
        mv "$model_real" "$stash"
        in_pack=yes
        trap restore_model EXIT
        echo "model was inside dist/atorie; set aside while the folder is rebuilt"
        ;;
    esac
  fi

  rm -rf "$pack" "$zip_path"
  mkdir -p "$pack/licences"
  cp "$release/atorie.exe" "$release/atorie-input.exe" "$release/atorie-voice.exe" "$pack/"
  cp "$repo_root/licences/ATTRIBUTIONS.md" "$repo_root/licences/CMU-ARCTIC-COPYING.txt" \
    "$repo_root/licences/Silero-VAD-MIT.txt" "$pack/licences/"
  cp "$repo_root/overlay/vendor/three.LICENSE" "$pack/licences/three.js-MIT.txt"
  third_party_rust "$pack/licences/THIRD-PARTY-RUST.txt"
  cp "$repo_root/README.md" "$pack/README-full.md"
  write_streamer_readme "$pack/README.txt"

  # The zip is made before any model is copied in, so it can never contain one.
  (cd "$dist" && zip -q -r -X "$zip_path" atorie) || fail "zip failed"
  listing="$(unzip -Z1 "$zip_path")"
  case "$listing" in
    *.onnx*) fail "the zip contains a model file; not allowed" ;;
  esac

  if [ "$in_pack" = yes ]; then
    restore_model
  elif [ -n "$model" ]; then
    cp "$model" "$pack/$model_name"
  fi
  if [ -n "$model" ]; then
    local final
    final="$(shasum -a 256 "$pack/$model_name" | awk '{print $1}')"
    [ "$final" = "$model_sha256" ] || fail "the model in $pack is not intact (SHA-256 $final)"
    echo "model at $pack/$model_name: SHA-256 $final (owner's use, not in the zip)"
  fi

  echo "wrote $zip_path"
  unzip -l "$zip_path"
}

if [ "${BASH_SOURCE[0]}" = "$0" ]; then
  main "$@"
fi
