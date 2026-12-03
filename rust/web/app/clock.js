// The analysis time line of a page. Frames from a capture track carry the capture's own clock
// (VideoFrame timestamps), which starts again with every track: when the capture card is reopened
// (another device, the sound turned on) the time would go back to 0, and every reading would wait
// until the new time passed the old one. So each track's clock is anchored to the page's clock
// (`origin`, ms since the epoch: where the main thread's time line starts) when the track starts,
// and again if the two drift apart by more than a few seconds (a jump in the card's clock), and the
// time line never goes back. Without an origin (a recording, timed by its own media time) a new
// track goes on from where the last one stopped.
export class Timeline {
  constructor() {
    this.last = null; // the last time handed out (s)
    this.base = null; // track clock + base = time line
    this.origin = null;
  }

  // a new track begins
  track(origin) {
    this.base = null;
    this.origin = origin == null ? null : origin;
  }

  // the time (s) of a frame stamped `ts` (s, the track's clock), read at `wallMs` (ms since the epoch)
  at(ts, wallMs) {
    const wall = this.origin != null ? (wallMs - this.origin) / 1000 : null;
    if (this.base == null || (wall != null && Math.abs(ts + this.base - wall) > 5)) {
      this.base = (wall != null ? wall : this.last == null ? 0 : this.last) - ts;
    }
    let t = ts + this.base;
    if (this.last != null && t <= this.last) t = this.last + 0.001;
    this.last = t;
    return t;
  }
}
