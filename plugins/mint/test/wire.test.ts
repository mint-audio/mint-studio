import assert from "node:assert/strict";
import { test } from "node:test";
import { trackFromItem, trackFromView } from "../src/wire.ts";

const BASE = "https://mint.example.test";

test("Mint's placeholder artist becomes an empty artist; a real one is kept as sent", () => {
  for (const placeholder of ["Unknown Artist", "Unknown artist", " unknown ARTIST "]) {
    assert.equal(trackFromView(BASE, { id: "t", title: "Tone", artist: placeholder }).artist, "", placeholder);
    assert.equal(trackFromItem(BASE, { id: "t", title: "Tone", artist: placeholder }).artist, "", placeholder);
  }
  assert.equal(trackFromView(BASE, { id: "t", title: "Tone", artist: "" }).artist, "");
  assert.equal(trackFromView(BASE, { id: "t", title: "Tone", artist: "Unknown Artists Collective" }).artist, "Unknown Artists Collective");
  assert.equal(trackFromItem(BASE, { id: "t", title: "Tone", artist: "Imaginary Band" }).artist, "Imaginary Band");
});
