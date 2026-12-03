// What the parts of the review page share (review.js and its review_*.js).
export const S = {
  // what is on show: { kind: "rec" | "session" | "host", id, name, record }, its review data, the battle
  src: null, rec: null, cur: null,
  // the recording whose reading the list waits for, to open it when it is read
  waitingFor: null,
  // what the player asked for on a recording whose file has to be chosen again first: { id, act }
  need: null,
  // a live session's battle with its recording, the live page's: { meta, file }
  liveRec: null,
  // the life being played to its death, { from, stop } in the playhead's seconds
  lifePlay: null,
};
