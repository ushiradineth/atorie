# Personal mood calibration decision

2026-12-29. **Don't build mood calibration.** No app changes.

The wider, strict-onset test does not meet the build gates. The frozen method gets
47.9% happy/excited, 61.5% angry and 41.2% sad within four seconds. Angry is almost
unchanged from shipped 60%; happy and sad remain below 60%. Calm reading averages
4.95 changes/minute, above the ceiling of four, and recovery fails in 42/180 cases.

## Data and counting

Use the reviewer's cached `rv-<speaker>-<holdout>.json` traces and `review_onsets`
test from `/private/tmp/claude-501/s/437261729011/scratchpad/rv`, copied without edits.
This revision runs numeric replay only: no new recording, audio extraction or inference.
The source test streams production `Emotion::process` with contiguous 256-sample
blocks, three-second windows, RMS -50 dBFS speech proxy and 200 ms simulated cost.
It does not measure live capture, Silero, presentation latency or Windows speed.

Nine CREMA-D speakers have enough material for sentence-disjoint enrolment/testing;
eight sparse speakers do not. Keep the original five tuning/four report speaker split.
The three holdouts partition twelve sentence IDs; every eligible held-out emotional
clip starts an onset stream once, after 40 seconds of neutral. Same-mood continuation
fills the nine-second emotional section. No enrolled audio or sentence is tested.
There are **135 distinct report onsets: 43 happy, 40 angry, 52 sad**, across four people.
Five enrolment seeds give 675 personal-profile trials: 215/200/260 by mood. Those seeds
reuse the same 135 onsets and are not independent recordings or extra speakers.

Count a hit only when the correct mood is **entered after onset**, at `40 < t <= 44 s`.
An already-active correct mood at 40 seconds earns no hit merely by persisting.
Report it separately; leaving and re-entering after onset may legitimately earn a hit.
Onset rates pool clips and seeds; calm rates average profiles. Speaker/holdout
ranges below expose the variation.

Enrolment targets about 5, 8 or 12 seconds per mood, retaining final windows whole:
achieved ranges are 5.0–7.9, 8.0–10.9 and 12.0–14.9 seconds. Neutral targets 15 seconds,
using all available training neutral when less is available: 14.2–17.8 seconds.
Each training feature window is the first three seconds of a clip. Several acted takes
may make calibration easier than one continuous performance per mood.

## Frozen method and controls

Keep the original selection; do not retune on the wider report data. The winner of
the original 78 tuning configurations uses 12-second targets and nearest class means,
with eleven features: level, median/high pitch, log H/S/A/N/U probabilities plus
fear, disgust and unknown probabilities already computed by SenseVoice.
Four class means share neutral SDs with the existing floors; extra probability floors
are 1. Score is negative mean squared standardized distance. Require a winner margin
of .1 and advantage over neutral of 1. Smooth over .5 seconds, hold four seconds;
clear neutral cancels the hold and ambiguous rejection waits for expiry.

The original alternatives were per-mood feature directions/thresholds and ridge
linear scores shrunk toward general-rule directions, using eight or eleven features.
The personal methods cover neutral and the three target moods; shipped retains surprise.
All fit a numbers-only 4 KB profile; the selected payload was at most 1,177 JSON bytes
before rounding, excluding mouth data. Rounded profile round-trips remain untested.

## Main report results

H/A/S means happy-or-hype, angry, sad. Already-active percentages use the same trial
denominators as new entries. Calm reading loops 300 seconds of each holdout's neutral
clips; these are only several seconds of unique speech, not independent normal talk.
Recovery here is after a five-second emotional opening and 90 seconds of neutral:
neutral within 30 seconds, then at least 90% neutral over the last minute. Baseline
has 36 such cases; personal has 180 after repeating with five enrolment seeds.

| Setting | New H/A/S within 4 s % | Already active H/A/S % | Calm changes/min | Opening recovery |
|---|---|---|---:|---:|
| Shipped, calibration skipped | 44.2/60.0/28.8 | 0/0/0 | 2.30 | 36/36 |
| Personal means, 5 s | 46.0/64.5/46.5 | 7.0/1.5/11.2 | 5.27 | 120/180 |
| Personal means, 8 s | 46.5/59.0/40.4 | 5.1/3.5/10.0 | 4.86 | 135/180 |
| Frozen personal means, 12 s | 47.9/61.5/41.2 | 1.9/0/11.2 | 4.95 | 138/180 |

Shipped new-entry counts are 19/43, 24/40, 15/52. Frozen personal counts are
103/215, 123/200, 107/260; already-active counts are 4/215, 0/200, 29/260.
The earlier shipped-sad 0% and personal-sad 25% came from four onsets per mood,
not all held-out clips. They do not describe the wider data.

| Spread of new-entry rates | Happy % | Angry % | Sad % |
|---|---:|---:|---:|
| Shipped, across four speakers | 20.0–76.9 | 30.0–90.0 | 0–46.2 |
| Frozen personal, across four speakers | 40.0–58.0 | 46.0–84.0 | 27.7–70.8 |
| Shipped, across three holdouts | 25.0–66.7 | 50.0–68.8 | 8.3–56.3 |
| Frozen personal, across three holdouts | 20.0–66.7 | 43.3–83.8 | 28.3–70.0 |

Across enrolment seeds, frozen personal H/A/S ranges are 44.2–53.5/52.5–65.0/38.5–46.2%.
Report speakers remain four people; the extra trials expose sentence and take sensitivity.

## Calm reading and recovery by speaker

A–D consistently identify the four report speakers. Personal figures use the frozen
12-second method, averaging three holdouts and five seeds. Calm ranges are per profile;
wrong entries count non-neutral episodes per five minutes, not returns to neutral.

| Speaker | Shipped calm/min | Personal calm/min [range] | Wrong entries, shipped/personal | Recovery, shipped/personal |
|---|---:|---|---:|---:|
| A | 2.53 | .24 [0–3.6] | 6.33/.60 | 9/9; 45/45 |
| B | 2.93 | 12.33 [.4–20.8] | 7.33/33.13 | 9/9; 9/45 |
| C | .93 | 4.08 [0–8.0] | 2.33/10.20 | 9/9; 45/45 |
| D | 2.80 | 3.13 [0–16.6] | 7.00/7.87 | 9/9; 39/45 |

Wrong entries average 12.95 per five minutes versus shipped 5.75. Across holdouts,
frozen personal calm means are 6.91, 3.74 and 4.19/minute. Thus the original holdout's
pooled 3.74 was not evidence that calm reading reliably passes the ceiling.
**All 18 recovery failures in the first run came from B**, across both its minute-long
emotion and unusual-opening checks. Other speakers passed those first recovery cases.
The wider opening test finds 36 failures from B and six from D. It does not broaden
the original sustained-emotion test; retention after a minute is not a new onset.

## Other methods, risks and next experiment

Fixed eight-second comparisons also fail: threshold with eight features and .5 contrast
gives new H/A/S 36.3/60.0/32.3%, calm 9.78/minute. Linear with eleven features and
ridge penalty 60 gives 50.2/67.5/52.3%, calm 13.74/minute.
Nearest means with reject advantage .3 give 46.5/62.0/50.8% and 7.91/minute using
eight features, or 46.5/59.0/47.7% and 9.81/minute using eleven. No safe ceiling
for all personal methods is established; these tested settings miss the joint gates.

The **70% contrast comparison still has only four distinct onsets per mood**, repeated
with five profiles. Recounting new entries gives personal 75/40/25%, shipped 25/25/0;
personal sad is already active in 3/20 trials, separately from its 5/20 new entries.
This numeric feature-contraction proxy was not revalidated across the 135 onsets and
cannot establish the required robust 70% advantage. Earlier +/-6 dB waveform tests
also raised calm changes to 6.55/5.30 per minute, but cover only 60 seconds of reading.
Constructed neutral-as-sad and duplicate-anger enrolments collapsed recognition;
a class-separation guard caught those duplicates, not all bad acting. No automatic
fallback or different-mic response was validated. Skipping calibration remains shipped.

Worth trying later: personal data does help sad, from 28.8% to 46.5% in the pooled
strict-entry count with five-second enrolment, but calm worsens from 2.30 to 5.27/minute.
That gain is worth an owner-specific experiment with more unique neutral and mild
speech, separate sentences and sessions, and a stronger reject rule. It does not yet
justify building calibration, a new protocol, panel flow or profile schema.

Acted clips by other people are not the owner's live voice. The final check belongs
to the manager with the owner on their Windows PC: five tries per mood, at least
10/15 correct within four seconds and 3/5 each, and at most five wrong moods in five
minutes of normal talk. Keep the app and v1 profile loading unchanged until that evidence exists.
