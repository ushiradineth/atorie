# Attributions and licences

Atorie's Windows programs include the third-party works below. The full licence text for each is in this
folder. `THIRD-PARTY-RUST.txt` lists every Rust crate built into the programs, with its licence and the
text of each distinct licence. The package script writes that file from the locked dependency versions.

| Work | Where it is used | Licence | Text |
|---|---|---|---|
| three.js r128 (`three.min.js`) | The character and overlay page, built into `atorie.exe` | MIT | `three.js-MIT.txt` |
| Silero VAD v6.3 (`silero_vad.onnx`, unmodified) | Speech gate in `atorie-voice.exe`, built in | MIT | `Silero-VAD-MIT.txt` |
| CMU ARCTIC (vowel templates in `atorie-voice`, derived as MFCC means and one shared standard deviation) | Mouth shapes in `atorie-voice.exe`, built in | CMU licence: free use with attribution | `CMU-ARCTIC-COPYING.txt` |
| Rust crates (listed in `THIRD-PARTY-RUST.txt`) | All three programs | As each crate states | `THIRD-PARTY-RUST.txt` |

## CMU ARCTIC

The vowel templates were built from the CMU ARCTIC speech databases by Alan W. Black and John Kominek,
Carnegie Mellon University (2003), http://festvox.org/cmu_arctic/. The speech recordings themselves are not
in Atorie. Only numbers derived from them are, and the licence above applies to those numbers.

## SenseVoiceSmall (optional, not in this download)

The optional emotion model is not in this zip. The streamer downloads it separately, as the README says.

- The model is SenseVoiceSmall by FunAudioLLM. Its licence is the FunASR Model Open Source License
  Agreement v1.1 with the SenseVoiceSmall clarification. That requires crediting the source and authors and
  keeping the SenseVoiceSmall name. Model page: https://huggingface.co/FunAudioLLM/SenseVoiceSmall
- The file the README links to is an ONNX conversion (INT8) published by csukuangfj, from the sherpa-onnx
  project: https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17 . Check that
  repository's own terms before you redistribute the file. Atorie does not redistribute it.
