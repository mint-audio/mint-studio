// The little of Signalsmith Stretch (MIT) that Mint uses, for Rust.
#include "signalsmith-stretch.h"

using Stretch = signalsmith::stretch::SignalsmithStretch<float>;

extern "C" {
Stretch *mint_stretch_new(float rate) {
	// The same seed each time, so a transition made again sounds the same.
	auto *s = new Stretch(1);
	s->configure(2, int(rate * 0.1f), int(rate * 0.025f));
	return s;
}
void mint_stretch_free(Stretch *s) { delete s; }
// Moves the pitch. A voice keeps its own character then, so nobody sounds like a chipmunk.
void mint_stretch_pitch(Stretch *s, float semitones, int voice) {
	s->setTransposeSemitones(semitones, 8000.0f / 44100.0f);
	if (voice) s->setFormantFactor(1, true);
}
// Moves the pitch by a frequency multiplier; `tonality` is the limit as a multiple of the sample rate.
void mint_stretch_transpose(Stretch *s, float factor, float tonality) { s->setTransposeFactor(factor, tonality); }
int mint_stretch_lead(Stretch *s, float speed) { return s->outputSeekLength(speed); }
void mint_stretch_start(Stretch *s, const float *left, const float *right, int length) {
	const float *in[2] = {left, right};
	s->outputSeek(in, length);
}
void mint_stretch_run(Stretch *s, const float *left, const float *right, int length, float *outLeft, float *outRight, int outLength) {
	const float *in[2] = {left, right};
	float *out[2] = {outLeft, outRight};
	s->process(in, length, out, outLength);
}
}
