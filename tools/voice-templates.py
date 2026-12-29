#!/usr/bin/env python3
"""Build numeric mouth assets from local CMU ARCTIC; never downloads anything.

build requires numpy/scipy. eval runs the Rust processor on local corpora (no
Python inference, recordings, model text or network access). See --help.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import math
import struct
import wave

SHAPES = ("aa ah ae ay aw", "ih iy ey", "uw uh w", "eh", "ao ow")
PHONES = {p: k for k, phones in enumerate(SHAPES) for p in phones.split()}
ROOT = Path(__file__).resolve().parents[1]


def labels(path):
    start = 0.0
    for line in path.read_text().splitlines()[1:]:
        fields = line.split()
        if len(fields) >= 3:
            end = float(fields[0])
            yield start, end, fields[2]
            start = end


def build(args):
    import numpy as np
    from scipy.fft import dct

    n, sr = 512, 16000
    mel = lambda f: 2595 * np.log10(1 + f / 700)
    hz = lambda m: 700 * (10 ** (m / 2595) - 1)
    bins = np.floor((n + 1) * hz(np.linspace(mel(80), mel(7600), 28)) / sr).astype(int)
    filters = np.zeros((26, 257))
    for k in range(26):
        a, b, c = bins[k:k + 3]
        filters[k, a:b] = np.arange(b - a) / (b - a)
        filters[k, b:c] = 1 - np.arange(c - b) / (c - b)
    window = np.hanning(n)
    rows = [[] for _ in range(8)]
    speakers = sorted(set(args.speakers.split(',')))
    for path in sorted(args.arctic.glob('*.wav')):
        if path.stem.split('-')[0] not in speakers:
            continue
        with wave.open(str(path)) as wav:
            if (wav.getframerate(), wav.getnchannels(), wav.getsampwidth()) != (sr, 1, 2):
                raise ValueError('ARCTIC must be 16 kHz mono PCM16')
            audio = np.frombuffer(wav.readframes(wav.getnframes()), '<i2') / 32768.
        for a, b, phone in labels(path.with_suffix('.lab')):
            if phone in PHONES and b - a >= .05:
                k = PHONES[phone]
                centers = np.arange(a + .3 * (b - a), b - .3 * (b - a) + .001, .01)
            elif phone in ('m', 'b', 'p'):
                k = 5 + ('m', 'b', 'p').index(phone)
                centers = np.arange(a, b, .016)
            else:
                continue
            for center in centers:
                i = int(center * sr) - n // 2
                if i < 0 or i + n > len(audio):
                    continue
                f = audio[i:i + n]
                emphasized = np.concatenate((f[:1], f[1:] - .97 * f[:-1]))
                power = abs(np.fft.rfft(emphasized * window)) ** 2
                rows[k].append(dct(np.log(filters @ power + 1e-9), norm='ortho')[1:13])
    if any(not row for row in rows):
        raise ValueError('each vowel and closed class needs training frames')
    means = [np.mean(row, axis=0).tolist() for row in rows]
    sd = np.sqrt(np.mean([np.var(row, axis=0) for row in rows[:5]], axis=0))
    result = dict(vowels=means[:5], closed=means[5:], sd=sd.tolist(),
                  source='CMU ARCTIC; http://www.festvox.org/cmu_arctic/',
                  speakers=speakers, frames=[len(row) for row in rows])
    args.output.write_text(json.dumps(result, indent=2) + '\n')


def evaluate(args):
    env = dict(os.environ, ATORIE_ARCTIC=str(args.arctic.resolve()), ATORIE_ESC=str(args.esc.resolve()))
    result = subprocess.run(['cargo', 'test', '--release', '--locked', '-p', 'atorie-voice', '--lib',
                    'mouth::evaluation::local_corpora', '--', '--ignored', '--nocapture',
                    '--test-threads=1'], cwd=ROOT / 'app', env=env, check=False)
    raise SystemExit(result.returncode)


def fixtures(args):
    """Keep source audio local; copy only the explicitly licensed test subset."""
    args.output.mkdir(parents=True, exist_ok=True)
    for speaker in ('bdl', 'slt'):
        for number in range(1, 11):
            stem = f'{speaker}-{number:04d}'
            with wave.open(str(args.arctic / (stem + '.wav'))) as source:
                if (source.getframerate(), source.getnchannels(), source.getsampwidth()) != (16000, 1, 2):
                    raise ValueError('ARCTIC must be 16 kHz mono PCM16')
                data = source.readframes(28800)
            with wave.open(str(args.output / (stem + '.wav')), 'wb') as out:
                out.setparams((1, 2, 16000, 0, 'NONE', 'not compressed'))
                out.writeframes(data)
            end = len(data) / 32000.
            lines = ['#']
            for a, b, phone in labels(args.arctic / (stem + '.lab')):
                lines.append(f'{min(b, end):.6f} 125 {phone}')
                if b >= end:
                    break
            (args.output / (stem + '.lab')).write_text('\n'.join(lines) + '\n')
    for name in ('silence', 'tone', 'clicks'):
        samples = []
        for i in range(8000):
            x = 0.0
            if name == 'tone':
                x = .2 * math.sin(2 * math.pi * 440 * i / 16000)
            elif name == 'clicks' and i % 1600 == 0:
                x = .6
            samples.append(round(x * 32767))
        with wave.open(str(args.output / f'generated-{name}.wav'), 'wb') as out:
            out.setparams((1, 2, 16000, 0, 'NONE', 'not compressed'))
            out.writeframes(struct.pack('<8000h', *samples))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    subs = parser.add_subparsers(dest='command', required=True)
    b = subs.add_parser('build', help='fit templates; keep held-out clip speakers out of --speakers')
    b.add_argument('--arctic', type=Path, required=True)
    b.add_argument('--speakers', default='awb,clb,jmk,ksp,rms')
    b.add_argument('--output', type=Path, default=ROOT / 'app/atorie-voice/assets/vowels.json')
    b.set_defaults(run=build)
    e = subs.add_parser('eval', help='LOSO mouth, gate, level, onset and CPU metrics on local corpora')
    e.add_argument('--arctic', type=Path, required=True)
    e.add_argument('--esc', type=Path, required=True)
    e.set_defaults(run=evaluate)
    f = subs.add_parser('fixtures', help='reproduce the 20 held-out excerpts and three generated WAVs')
    f.add_argument('--arctic', type=Path, required=True)
    f.add_argument('--output', type=Path, default=ROOT / 'app/atorie-voice/tests/clips')
    f.set_defaults(run=fixtures)
    args = parser.parse_args()
    args.run(args)


if __name__ == '__main__':
    main()
