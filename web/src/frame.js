// One step of the game loop (13 sec 3) with the resync (13 sec 3.2), shared by the shell and
// its Node smoke test so both run the same calls.

/**
 * Steps `game` to context time `nowUs`. When the frame falls behind, pauses the timeline and the
 * audio, catches up, and resumes the audio from where it paused, unless the catch-up died or
 * reached the goal: then its result is returned with the timeline still paused, so a death found
 * while catching up takes the same fade and respawn as any other (13 sec 4).
 * @param {{ frame(ctxUs: number): number[], pause(ctxUs: number): number, catch_up(): number[], done(): boolean }} game
 * @param {number} nowUs context time in µs
 * @param {{ stop(): void, resume(songUs: number): void }} audio
 * @returns {number[]} `[steps, behind, died, count_in_tick, checkpoint_tick, goal]`
 */
export function stepFrame(game, nowUs, audio) {
  const r = game.frame(nowUs);
  if (!r[1]) return r;
  const s = game.pause(nowUs);
  audio.stop();
  const c = game.catch_up();
  if (!c[2] && !c[5] && !game.done()) audio.resume(s);
  return c;
}
