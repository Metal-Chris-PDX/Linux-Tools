# HANDOFF: munin-adb-file-transfer (Micro-Step 1 of 3)
- **Goal:** Wire ONLY the Host Source file list (`host_files`) in `src/main.rs`. Do NOT touch ADB or remote device code yet.
- **Completed:** Release binary compiles cleanly (`eframe 0.29.1`, `rustc 1.85.1`).
- **Exact Next Step (Do ONLY this, then stop):**
  1. Inspect `src/main.rs` (`sed -n '1,260p' src/main.rs`) and `src/models.rs` (`cat src/models.rs`).
  2. Add a helper `refresh_host_files(&mut self)` in `src/main.rs` that reads `self.host_current_dir` with `std::fs::read_dir` and populates `self.host_files` (`Vec<LocalFile>`). Call it on startup.
  3. Replace the mock `File_0.txt` loop in the Host Source panel with `self.host_files` (with working checkboxes toggling `self.host_selected_files`, clicking directories to navigate into them, and working `Up` / `Home` / `Downloads` buttons).
  4. Run `cargo check --message-format=short`.
  5. Update `HANDOFF.md` to Micro-Step 2 (wire Android device storage & remote file listing) and STOP immediately.
- **Rules:** Keep changes minimal. Never downgrade crates or run `cargo update`.
