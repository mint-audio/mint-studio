"""onnxruntime (Python) cross-check; same chunking/fades as the Rust spike and Mint.
usage: python split.py <demucs|roformer> <cuda|dml|cpu> <device> <track.wav> <models-dir> [threads] [step%] [cuda-dll-dir]"""
import os, sys, time, wave
import numpy as np

name, prov, dev, track, models = sys.argv[1:6]
threads = int(sys.argv[6]) if len(sys.argv) > 6 else 6
step_pct = int(sys.argv[7]) if len(sys.argv) > 7 else 75
if len(sys.argv) > 8 and hasattr(os, "add_dll_directory"):
    os.add_dll_directory(sys.argv[8])
    os.environ["PATH"] = sys.argv[8] + os.pathsep + os.environ["PATH"]
import onnxruntime as ort

RATE, WINDOW, HOP, FRAMES, BINS = 44100, 2048, 441, 801, 1025

def read_wav(p):
    with wave.open(p) as w:
        assert w.getnchannels() == 2 and w.getframerate() == RATE and w.getsampwidth() == 2
        return (np.frombuffer(w.readframes(w.getnframes()), dtype="<i2").reshape(-1, 2).T.astype(np.float32) / 32768).copy()

song = read_wav(track)
length = song.shape[1]
secs = length / RATE
so = ort.SessionOptions()
so.intra_op_num_threads = threads
so.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_ALL
if prov == "cuda":
    eps = [("CUDAExecutionProvider", {"device_id": int(dev), "cudnn_conv_algo_search": "HEURISTIC", "cudnn_conv1d_pad_to_nc1d": "1"})]
elif prov == "dml":
    so.enable_mem_pattern = False
    so.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    eps = [("DmlExecutionProvider", {"device_id": int(dev)})]
else:
    eps = ["CPUExecutionProvider"]
f = "htdemucs_fp16weights.onnx" if name == "demucs" else "mel-roformer.fp16.onnx"
t = time.perf_counter()
sess = ort.InferenceSession(os.path.join(models, f), so, providers=eps)
load = time.perf_counter() - t
active = sess.get_providers()
size = 343980 if name == "demucs" else 8 * RATE
step = size * step_pct // 100
fade_len = size / 4 if name == "demucs" else RATE * 4 / 5
idx = np.arange(size)
fade = np.minimum((np.minimum(idx, size - 1 - idx) + 0.5) / fade_len, 1.0).astype(np.float32)
win = (0.5 - 0.5 * np.cos(2 * np.pi * np.arange(WINDOW) / WINDOW)).astype(np.float32)

def analyse(x):
    last = len(x) - 1
    pos = np.abs(np.arange(FRAMES)[:, None] * HOP + np.arange(WINDOW)[None, :] - WINDOW // 2)
    pos = np.where(pos > last, 2 * last - pos, pos)
    sp = np.fft.rfft(x[pos] * win, axis=1)  # frames x bins
    return np.concatenate([sp.real.T.ravel(), sp.imag.T.ravel()]).astype(np.float32)

def rebuild(spec, n):
    re = spec[: BINS * FRAMES].reshape(BINS, FRAMES).T
    im = spec[BINS * FRAMES :].reshape(BINS, FRAMES).T
    fr = np.fft.irfft(re + 1j * im, n=WINDOW, axis=1) * win
    total = WINDOW + HOP * (FRAMES - 1)
    out = np.zeros(total); sm = np.zeros(total)
    for a in range(FRAMES):
        out[a * HOP : a * HOP + WINDOW] += fr[a]
        sm[a * HOP : a * HOP + WINDOW] += win * win
    return (out[WINDOW // 2 : WINDOW // 2 + n] / np.maximum(sm[WINDOW // 2 : WINDOW // 2 + n], 1e-6)).astype(np.float32)

def run(piece):
    if name == "demucs":
        o = sess.run(["stems"], {"mix": piece[None]})[0]
        return o.reshape(4, 2, size)
    spec = np.concatenate([analyse(piece[0]), analyse(piece[1])]).reshape(1, 4, BINS, FRAMES)
    o = sess.run(["stems_spec"], {"mix_spec": spec})[0].ravel()
    h = 2 * BINS * FRAMES
    return np.stack([[rebuild(o[:h], size), rebuild(o[h:], size)]])

def hear():
    lead = size - step
    out = None; sm = np.zeros(length, np.float32); chunks = 0
    start = -lead
    while start < length:
        piece = np.zeros((2, size), np.float32)
        a, b = max(start, 0), min(start + size, length)
        piece[:, a - start : b - start] = song[:, a:b]
        found = run(piece); chunks += 1
        if out is None: out = np.zeros((found.shape[0], 2, length), np.float32)
        a0 = max(0, -start)
        n = min(size, length - start) - a0
        out[:, :, start + a0 : start + a0 + n] += found[:, :, a0 : a0 + n] * fade[a0 : a0 + n]
        sm[start + a0 : start + a0 + n] += fade[a0 : a0 + n]
        start += step
    return out / np.maximum(sm, 1e-6), chunks

first = song[:, :size].copy()
t = time.perf_counter(); run(first); first_t = time.perf_counter() - t
t = time.perf_counter(); run(first); second_t = time.perf_counter() - t
times = []
runs = int(os.environ.get("RUNS", "2"))
for _ in range(runs):
    t = time.perf_counter(); out, chunks = hear(); times.append(time.perf_counter() - t)
import ctypes
from ctypes import wintypes
class PMC(ctypes.Structure):
    _fields_ = [("cb", wintypes.DWORD), ("PageFaultCount", wintypes.DWORD)] + [(n, ctypes.c_size_t) for n in ("PeakWorkingSetSize", "WorkingSetSize", "QuotaPeakPagedPoolUsage", "QuotaPagedPoolUsage", "QuotaPeakNonPagedPoolUsage", "QuotaNonPagedPoolUsage", "PagefileUsage", "PeakPagefileUsage")]
pmc = PMC(); pmc.cb = ctypes.sizeof(pmc)
k = ctypes.WinDLL("kernel32", use_last_error=True); k.GetCurrentProcess.restype = wintypes.HANDLE
ps = ctypes.WinDLL("psapi")
ps.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PMC), wintypes.DWORD]
ps.GetProcessMemoryInfo(k.GetCurrentProcess(), ctypes.byref(pmc), pmc.cb)
ram = pmc.PeakWorkingSetSize / 2**20
print(f"RESULT model={name} provider={prov} active={active} device={dev} threads={threads} step={step_pct}% track={secs:.1f}s chunks={chunks} ort={ort.__version__}")
print(f"RESULT load={load:.2f}s first_chunk={first_t:.2f}s second_chunk={second_t:.3f}s split_run1={times[0]:.2f}s split_steady={times[-1]:.2f}s rtf={secs / times[-1]:.1f}x peak_ram={ram:.0f}MiB")
d = os.path.dirname(os.path.abspath(track))
def db(x): return 10 * np.log10(max(float(np.mean(x.astype(np.float64) ** 2)), 1e-20))
def corr(a, b): return float((a * b).sum() / np.sqrt((a.astype(np.float64) ** 2).sum() * (b.astype(np.float64) ** 2).sum()))
tv = read_wav(os.path.join(d, "truth_voice.wav"))
if name == "demucs":
    err = song - out.sum(0)
    print(f"RESULT raw_sum_snr_db={10 * np.log10(np.mean(song.astype(np.float64) ** 2) / max(np.mean(err.astype(np.float64) ** 2), 1e-20)):.1f}")
    for n, s in zip(["drums", "bass", "other", "voice"], out): print(f"RESULT stem={n} rms_db={db(s):.1f}")
    print(f"RESULT corr voice={corr(out[3], tv):.3f} drums={corr(out[0], read_wav(os.path.join(d, 'truth_drums.wav'))):.3f} bass={corr(out[1], read_wav(os.path.join(d, 'truth_bass.wav'))):.3f}")
else:
    print(f"RESULT stem=voice rms_db={db(out[0]):.1f} corr_with_truth={corr(out[0], tv):.3f}")
