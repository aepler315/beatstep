// Which worker replies still apply. The worker answers in the order it was asked, but the
// player can act while a request is out: a level built from the beats sent with it must not
// replace a level built from analysis installed since (a share's, or a newly analysed song's),
// and a share still opening is superseded by a newer song or share. Run the checks:
// node tools/web/epochs.test.mjs

export class Epochs {
  constructor() {
    this.analysis = 0; // bumped when the song's beats and structure are replaced
    this.share = 0; // bumped by every action that supersedes a share still opening
    this.level = 0; // bumped by every generation sent and every tileset change
  }

  /** A tileset was installed: a level still being generated for the previous one is dropped. */
  tilesetChanged() {
    this.level += 1;
  }

  /** The song's analysis was replaced: a new file analysed, or a share's analysis installed. */
  analysisChanged() {
    this.analysis += 1;
  }

  /**
   * A song file was picked: a share still opening, and a level still being generated, were for
   * the previous one. Until the new analysis is installed the worker holds the new track, so
   * nothing for the old song may come back and be shared (SPEC-NOTES 83g).
   */
  songPicked() {
    this.share += 1;
    this.level += 1;
  }

  /**
   * A share was opened, or an earlier one played anyway: the newest share wins. Returns a check
   * for the import just sent: true while no newer song or share has superseded it.
   */
  shareOpened() {
    const at = ++this.share;
    return () => at === this.share;
  }

  /**
   * Taken when a generation is sent: true while its level still matches the song's analysis
   * and no later generation or tileset change has superseded it.
   */
  generation() {
    const at = this.analysis;
    const lv = ++this.level;
    return () => at === this.analysis && lv === this.level;
  }
}
