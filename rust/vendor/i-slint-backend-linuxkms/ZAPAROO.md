# Local changes

This is `i-slint-backend-linuxkms` 1.18.0 from crates.io, with these changes, each marked
"Zaparoo":

- `release_display()` and `acquire_display()` in `lib.rs`, and the code they call.
- `drmoutput.rs` prefers a mode that is progressive, then at most 1080p, then 50 to 60 Hz, then
  the display's preferred one, and takes the largest of those left. Slint takes the last of the
  largest modes, which on a TV without a preferred mode is 1080p at 24 Hz.
- `ZAPAROO_KMS_MAX_RENDER_HEIGHT` caps the height drawn (240 or more), for boards whose GPU
  cannot fill the screen at 60 Hz. The display hardware scales the picture up; the mode does not change.

Slint's backend holds the display for its whole life, so nothing else can draw to it. The Frontend
has to stand aside while a game runs and take the screen back afterwards. Used under the Slint
Software License. Move it with every Slint bump, and drop it if Slint gains the same thing.
