# Zips made by other programs

Made for `tests/zips.rs` on 17 December 2026, from files written for this. All dates are 2025-07-14 09:30:20 UTC.

| File | Made by | What is special |
|---|---|---|
| `mac.zip` | macOS 27: `ditto -c -k --sequesterRsrc --keepParent "Goa trip" mac.zip`, which is what "Compress" in Finder does | `__MACOSX` and `.DS_Store`; the Tamil name has no UTF-8 flag. The number in `com.apple.provenance` is set to zeros |
| `linux.zip` | Info-ZIP 3.0: `zip -r -y linux.zip "Goa trip"` | A link, a program, a hidden file, an empty folder |
| `powershell.zip` | Windows PowerShell 5.1: `Compress-Archive` | `\` between folders, no Unix rights |
| `deflate64.zip` | 7-Zip: `7z a -tzip -mm=Deflate64 -mx=9 deflate64.zip far.txt` | The numbers 1 to 9000, three times: the repeats are over 32 KB apart, which only Deflate64 can use |
