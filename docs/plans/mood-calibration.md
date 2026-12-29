# Personal mood calibration decision

2026-12-29. **Don't build mood calibration.** No app changes.

The tuning winner hears report-speaker happy/excited and angry more often, but sad
reaches only 25% within four seconds and recovery fails in 18 of 120 cases.
Mean calm reading passes the research ceiling of four changes/minute, yet wrong
mood entries average 9.4 per five minutes, above the owner's limit of five.

## Experiment and limits

- Source revision `9de04a35cff4b87494ef3114c9731e07b308aabf`; release Rust 1.101.0,
  arm64 macOS; supplied SenseVoice int8 model, checksum validated by its loader.
- Local CREMA-D has 738 clips from 17 speakers; 486 are neutral/happy/angry/sad.
  Eight sparse speakers cannot support the requested sentence-disjoint enrolment.
  Use the other nine, 401 clips: five tuning, four report, preserving the existing
  speaker hash split. The earlier eight-person scores are not paired comparisons here.
- Local sentence fields were all null. Recover sentence codes from source filename
  metadata, reduce them to numeric IDs in temporary files, and retain no text.
  Freeze four of twelve sentence IDs for testing before tuning. Across every mood,
  enrolment uses only the other sentences. No enrolled waveform or sentence is tested.
- Five seeded random enrolment subsets per speaker share that fixed sentence holdout.
  The spread measures calibration-take choice, not five independent test populations.
  Enrolment uses first-three-second clip windows, stopping after the target duration;
  final windows are retained whole. Report emotional totals are 5.0–7.9, 8.0–10.9,
  or 12.1–14.9 seconds per mood; neutral is 15.1–17.4 seconds. Longest total is
  53.4–58.2 seconds, excluding quiet and vowels. This samples several acted takes,
  which may be easier than one continuous performance of each mood.
- Stream held-out audio through `Emotion::process`, contiguous 256-sample blocks,
  three-second windows, existing speech minimum, RMS -50 dBFS speech proxy and
  fixed 200 ms inference cost, giving approximately one analysis/second. This tests
  the emotion path, not live capture, Silero, presentation latency or Windows speed.
- Each speaker supplies 300 seconds of neutral reading; three streams of 40 seconds
  neutral, 68 seconds emotion, 90 seconds neutral; and three unusual openings of
  five seconds emotion followed by 90 seconds neutral. Held-out neutral has only
  6.9–9.5 unique seconds per speaker and is looped. These are dependent repeats.
- Cache per-window derived numbers once, then sweep without inference. The initial
  recording took 491 seconds; 78 tuning configurations took 6.69 seconds. Temporary
  production-engine verification took 7.25 seconds and matched all 140 selected-rule
  replay timelines within 1 ms. Timing figures are single runs, not CPU benchmarks.

Acted clips by other people are not the owner's live voice. The final check belongs
to the manager, with the owner, on their Windows PC: five attempts per mood,
10/15 correct within four seconds, at least 3/5 each, and at most five wrong moods
in five minutes of normal talk. No result here demonstrates that target.

## Methods

All methods fit comfortably alongside the existing profile below 4 KB. The largest
selected personal payload was 1,177 JSON bytes before rounding, excluding mouth data.
Profile fitting is unrounded; a two-decimal profile round-trip remains untested.
No waveform, transcript, vocabulary output or model text is retained.

Use the existing eight features: mean level, median/high pitch and log probabilities
H/S/A/N/U. Also try eleven features by adding fear, disgust and unknown probabilities
already computed in the permitted model classification row. Logs use the existing
`ln(p + .0001)` convention. Additional prosody descriptors are not computed by the engine.

1. Threshold/direction: choose each mood's single largest absolute contrast against
   enrolled neutral, with its observed sign; enter above .3/.5/.7/1/1.5 times contrast.
2. Linear: four ridge scores, penalty 20/60/100 toward fixed general-rule directions
   and intercepts. Happy favours H, angry A, sad S and lower prosody, neutral N.
   This preserves direction priors, not every guard in the shipped nonlinear rules.
3. Nearest class mean: four prototypes, shared neutral SD with existing feature floors;
   extra log-probability floors are 1. Score is negative mean squared standardized
   distance. Reject unless the winner beats the runner-up by .1 and beats neutral
   by .1/.3/.6/1/2. EMA time constant .5 seconds; mood hold four seconds; clear neutral
   cancels the hold, ambiguous rejection waits for expiry. Covers neutral and the
   three target moods; surprised is not a personal class. Shipped baseline keeps it.

Tune all duration/feature/method settings on five tuning speakers only. Prefer
settings with mean calm changes <=4/minute and every recovery passing, then maximize
minimum mood recall, then mean recall. Freeze the winner before report scoring:
12-second targets, eleven features, nearest means, neutral advantage 1, runner-up .1.
Tuning onset H/A/S is 92/68/72%, calm 1.73/minute, recovery 150/150. The matched
eight-feature version gives 96/64/60%, calm 1.63/minute, also full recovery.

## Report results

H means happy or hype. Onset is a correct state by four seconds after the 40-second
neutral prefix; sustained includes retention at 60 seconds into emotion. Each personal
row averages twenty profiles, four speakers times five enrolment seeds, on shared audio.
The skipped-calibration baseline has four speakers, not twenty independent trials.
Recovery requires neutral within 30 seconds and >=90% neutral in the last minute,
separately after the long emotion and the unusual opening.

| Setting | Onset H/A/S % | Sustained H/A/S % | Calm changes/min | Recovery passed |
|---|---|---|---:|---:|
| Shipped, calibration skipped | 50/50/0 | 100/75/0 | 2.30 | 24/24 |
| Frozen nearest means, 5 s | 70/40/50 | 75/80/85 | 4.04 | 87/120 |
| Frozen nearest means, 8 s | 80/50/25 | 80/75/75 | 3.54 | 93/120 |
| Selected nearest means, 12 s | 75/70/25 | 75/75/55 | 3.74 | 102/120 |

Across seeds, onset H/A/S ranges are 50–100/0–75/25–75% at 5 seconds,
75–100/25–75/25–25% at 8 seconds, and 75–75/50–75/25–25% at 12 seconds.
Selected individual profile calm rates range 0–14.6/minute; wrong entries average
9.4 per five minutes versus baseline 5.75. Selected recovery is 51/60 for each
opening type. More enrolment does not consistently improve sad or stability.

Predeclared eight-second method comparisons, separate from the selected setting:

| Method; features | Onset H/A/S % | Calm changes/min | Recovery % |
|---|---|---:|---:|
| Threshold, .5 contrast; 8 or 11 | 65/85/30 | 10.14 | 35 |
| Linear, penalty 60; 8 | 45/75/25 | 11.58 | 40 |
| Linear, penalty 60; 11 | 45/75/35 | 13.42 | 25 |
| Means, neutral advantage .3; 8 | 85/50/30 | 4.37 | 85 |
| Means, neutral advantage .3; 11 | 85/45/40 | 8.78 | 47.5 |

## Risks and decision boundary

| Selected method stress | Onset H/A/S % | Observation |
|---|---|---|
| 70% emotional contrast | 75/40/25 | Shipped at the same contrast: 25/25/0 |
| 50% emotional contrast | 75/15/15 | Shipped at the same contrast: 0/0/0 |
| Runtime gain -6 dB | 95/45/50 | 6.55 calm changes/minute |
| Runtime gain +6 dB | 75/55/0 | 5.30 calm changes/minute |
| Sad enrolment is neutral talk | 75/70/0 | Sad collapses |
| Angry enrolled again as sad | 80/0/0 | Both negative moods collapse |

Contrast contracts emotional-window features toward enrolled neutral before smoothing;
it is a numeric stress proxy, not recorded milder acting. Both contrast baselines run
through the copied production engine. Gains scale actual held-out waveforms, clip to
[-1,1], and rerun extraction with enrolment unchanged. Gain reading lasts 60 seconds,
so those rates have less exposure than the five-minute main test. A different mic's
frequency response remains untested. No gain detector or automatic fallback was validated.

A proposed bad-take guard rejects any pair of class centres less than .5 shared-SD
RMS apart. It rejects all 20 neutral-as-sad and all 20 duplicated-anger profiles, with
0/20 rejections of valid profiles. This detects constructed collapsed takes, not all
bad acting. Rejecting preserves the prior profile or uses the shipped skipped-calibration
path; it does not create reliable sad recognition.

Don't build: the selected report sad result misses 60%, recovery fails, and normal-talk
wrong entries exceed the owner's limit. The 70% proxy improves on today but does not
repair those failures. Observed sad onset tops out at 50% among these predeclared normal
report comparisons; that is a ceiling of this experiment, not proof about all methods.
A next study needs more unique neutral and mild live speech, independent sentence
partitions and sessions, and evidence that those overlap less with sad in derived
features. Run an owner-specific numbers-only experiment before changing protocol,
panel, engine or profile. Keep v1 loading and existing calibration unchanged.
