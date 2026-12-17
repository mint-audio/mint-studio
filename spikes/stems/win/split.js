// Windows/any-OS cross-check of the Rust spike using onnxruntime-node (same chunking/fades as Mint's stems module).
// usage: node split.js <demucs|roformer> <cpu|dml|cuda> <deviceId> <track.wav> <models-dir> [threads] [step%]
const ort = require('onnxruntime-node');
const fs = require('fs');
const path = require('path');
const RATE = 44100, WINDOW = 2048, HOP = 441, FRAMES = 801, BINS = 1025;

function readWav(file) {
  const b = fs.readFileSync(file);
  let p = 12, fmt, data;
  while (p < b.length) {
    const id = b.toString('ascii', p, p + 4), n = b.readUInt32LE(p + 4);
    if (id === 'fmt ') fmt = { ch: b.readUInt16LE(p + 10), rate: b.readUInt32LE(p + 12), bits: b.readUInt16LE(p + 22) };
    if (id === 'data') { data = b.subarray(p + 8, p + 8 + n); break; }
    p += 8 + n + (n & 1);
  }
  if (fmt.ch !== 2 || fmt.rate !== RATE || fmt.bits !== 16) throw new Error('need 16-bit 44.1k stereo');
  const len = data.length / 4, L = new Float32Array(len), R = new Float32Array(len);
  for (let i = 0; i < len; i++) { L[i] = data.readInt16LE(i * 4) / 32768; R[i] = data.readInt16LE(i * 4 + 2) / 32768; }
  return [L, R];
}

function fft(re, im, inverse) { // radix-2, in place
  const n = re.length;
  for (let i = 1, j = 0; i < n; i++) {
    let bit = n >> 1;
    for (; j & bit; bit >>= 1) j ^= bit;
    j ^= bit;
    if (i < j) { [re[i], re[j]] = [re[j], re[i]]; [im[i], im[j]] = [im[j], im[i]]; }
  }
  for (let len = 2; len <= n; len <<= 1) {
    const ang = (2 * Math.PI / len) * (inverse ? 1 : -1), wr = Math.cos(ang), wi = Math.sin(ang);
    for (let i = 0; i < n; i += len) {
      let cr = 1, ci = 0;
      for (let k = 0; k < len / 2; k++) {
        const a = i + k, b = a + len / 2;
        const tr = re[b] * cr - im[b] * ci, ti = re[b] * ci + im[b] * cr;
        re[b] = re[a] - tr; im[b] = im[a] - ti; re[a] += tr; im[a] += ti;
        const nr = cr * wr - ci * wi; ci = cr * wi + ci * wr; cr = nr;
      }
    }
  }
}
const win = Float32Array.from({ length: WINDOW }, (_, i) => 0.5 - 0.5 * Math.cos(2 * Math.PI * i / WINDOW));

function analyse(sound, out, off) {
  const re = new Float64Array(WINDOW), im = new Float64Array(WINDOW), last = sound.length - 1;
  for (let at = 0; at < FRAMES; at++) {
    for (let i = 0; i < WINDOW; i++) {
      let from = Math.abs(at * HOP + i - WINDOW / 2);
      if (from > last) from = 2 * last - from;
      re[i] = sound[from] * win[i]; im[i] = 0;
    }
    fft(re, im, false);
    for (let k = 0; k < BINS; k++) { out[off + k * FRAMES + at] = re[k]; out[off + BINS * FRAMES + k * FRAMES + at] = im[k]; }
  }
}
function rebuild(spec, off, size) {
  const total = WINDOW + HOP * (FRAMES - 1), out = new Float64Array(total), sum = new Float64Array(total);
  const re = new Float64Array(WINDOW), im = new Float64Array(WINDOW);
  for (let at = 0; at < FRAMES; at++) {
    for (let k = 0; k < BINS; k++) {
      const r = spec[off + k * FRAMES + at], m = spec[off + BINS * FRAMES + k * FRAMES + at];
      re[k] = r; im[k] = m;
      if (k > 0 && k < WINDOW / 2) { re[WINDOW - k] = r; im[WINDOW - k] = -m; }
    }
    im[0] = 0; im[WINDOW / 2] = 0;
    fft(re, im, true);
    for (let i = 0; i < WINDOW; i++) { out[at * HOP + i] += re[i] / WINDOW * win[i]; sum[at * HOP + i] += win[i] * win[i]; }
  }
  const o = new Float32Array(size);
  for (let i = 0; i < size; i++) o[i] = out[i + WINDOW / 2] / Math.max(sum[i + WINDOW / 2], 1e-6);
  return o;
}

async function main() {
  const [name, prov, dev, trackFile, models] = process.argv.slice(2, 7);
  const threads = +(process.argv[7] || 6), stepPct = +(process.argv[8] || 75);
  const song = readWav(trackFile), length = song[0].length, secs = length / RATE;
  const so = { graphOptimizationLevel: process.env.OPT || 'all', intraOpNumThreads: threads, logSeverityLevel: 3 };
  if (prov === 'dml') { so.executionProviders = [{ name: 'dml', deviceId: +dev }]; so.enableMemPattern = false; so.executionMode = 'sequential'; }
  else if (prov === 'cuda') so.executionProviders = [{ name: 'cuda', deviceId: +dev }];
  else so.executionProviders = ['cpu'];
  const file = name === 'demucs' ? 'htdemucs_fp16weights.onnx' : 'mel-roformer.fp16.onnx';
  let t = process.hrtime.bigint();
  const sess = await ort.InferenceSession.create(path.join(models, file), so);
  const secsSince = (t0) => Number(process.hrtime.bigint() - t0) / 1e9;
  const load = secsSince(t);
  const size = name === 'demucs' ? 343980 : 8 * RATE, step = Math.floor(size * stepPct / 100), fadeLen = name === 'demucs' ? size / 4 : RATE * 4 / 5;
  const fade = Float32Array.from({ length: size }, (_, i) => Math.min((Math.min(i, size - 1 - i) + 0.5) / fadeLen, 1));
  const run = async (piece) => {
    if (name === 'demucs') {
      const o = await sess.run({ mix: new ort.Tensor('float32', Float32Array.from([...piece[0], ...piece[1]]), [1, 2, size]) });
      const d = o.stems.data, r = [];
      for (let s = 0; s < 4; s++) r.push([d.subarray(s * 2 * size, s * 2 * size + size), d.subarray(s * 2 * size + size, (s + 1) * 2 * size)]);
      return r;
    }
    const spec = new Float32Array(4 * BINS * FRAMES);
    analyse(piece[0], spec, 0); analyse(piece[1], spec, 2 * BINS * FRAMES);
    const o = await sess.run({ mix_spec: new ort.Tensor('float32', spec, [1, 4, BINS, FRAMES]) });
    return [[rebuild(o.stems_spec.data, 0, size), rebuild(o.stems_spec.data, 2 * BINS * FRAMES, size)]];
  };
  const hear = async () => {
    const lead = size - step; let out = null; const sum = new Float32Array(length); let chunks = 0;
    for (let start = -lead; start < length; start += step) {
      const piece = [0, 1].map(c => { const a = new Float32Array(size); for (let i = 0; i < size; i++) { const at = start + i; a[i] = at >= 0 && at < length ? song[c][at] : 0; } return a; });
      const found = await run(piece); chunks++;
      if (!out) out = found.map(() => [new Float32Array(length), new Float32Array(length)]);
      for (let i = 0; i < size; i++) {
        const at = start + i; if (at < 0) continue; if (at >= length) break;
        for (let s = 0; s < found.length; s++) { out[s][0][at] += found[s][0][i] * fade[i]; out[s][1][at] += found[s][1][i] * fade[i]; }
        sum[at] += fade[i];
      }
    }
    for (const s of out) for (const c of s) for (let i = 0; i < length; i++) c[i] /= Math.max(sum[i], 1e-6);
    return { out, chunks };
  };
  const first = song.map(c => c.subarray(0, size));
  t = process.hrtime.bigint(); await run(first); const firstChunk = secsSince(t);
  t = process.hrtime.bigint(); await run(first); const second = secsSince(t);
  const times = []; let res;
  const runs = +(process.env.RUNS || 2);
  for (let r = 0; r < runs; r++) { t = process.hrtime.bigint(); res = await hear(); times.push(secsSince(t)); }
  const steady = times[times.length - 1];
  console.log(`RESULT model=${name} provider=${prov} device=${dev} threads=${threads} step=${stepPct}% track=${secs.toFixed(1)}s chunks=${res.chunks} ort=${require('onnxruntime-node/package.json').version}`);
  console.log(`RESULT load=${load.toFixed(2)}s first_chunk=${firstChunk.toFixed(2)}s second_chunk=${second.toFixed(3)}s split_run1=${times[0].toFixed(2)}s split_steady=${steady.toFixed(2)}s rtf=${(secs / steady).toFixed(1)}x peak_rss=${(process.resourceUsage().maxRSS / 1024).toFixed(0)}MiB`);
  const e = (a) => { let s = 0; for (const c of a) for (let i = 0; i < c.length; i++) s += c[i] * c[i]; return s / (2 * length); };
  const db = (x) => (10 * Math.log10(Math.max(x, 1e-20))).toFixed(1);
  const stems = res.out; let voice, others;
  if (name === 'demucs') {
    const sumAll = [new Float32Array(length), new Float32Array(length)];
    for (const s of stems) for (let c = 0; c < 2; c++) for (let i = 0; i < length; i++) sumAll[c][i] += s[c][i];
    const err = song.map((c, ch) => c.map((v, i) => v - sumAll[ch][i]));
    console.log(`RESULT raw_sum_snr_db=${(10 * Math.log10(e(song) / Math.max(e(err), 1e-20))).toFixed(1)}`);
    ['drums', 'bass', 'other', 'voice'].forEach((n, i) => console.log(`RESULT stem=${n} rms_db=${db(e(stems[i]))}`));
    if (fs.existsSync(path.join(path.dirname(trackFile), 'truth_voice.wav'))) {
      const corr = (a, b) => { let ab = 0, aa = 0, bb = 0; for (let c = 0; c < 2; c++) for (let i = 0; i < length; i++) { ab += a[c][i] * b[c][i]; aa += a[c][i] ** 2; bb += b[c][i] ** 2; } return (ab / Math.sqrt(aa * bb)).toFixed(3); };
      const T = (n) => readWav(path.join(path.dirname(trackFile), `truth_${n}.wav`));
      console.log(`RESULT corr voice=${corr(stems[3], T('voice'))} drums=${corr(stems[0], T('drums'))} bass=${corr(stems[1], T('bass'))}`);
    }
  } else {
    const T = readWav(path.join(path.dirname(trackFile), 'truth_voice.wav'));
    let ab = 0, aa = 0, bb = 0; for (let c = 0; c < 2; c++) for (let i = 0; i < length; i++) { ab += stems[0][c][i] * T[c][i]; aa += stems[0][c][i] ** 2; bb += T[c][i] ** 2; }
    console.log(`RESULT stem=voice rms_db=${db(e(stems[0]))} corr_with_truth=${(ab / Math.sqrt(aa * bb)).toFixed(3)}`);
  }
}
main().catch(e => { console.error('FAIL', e.message || e); process.exit(1); });
