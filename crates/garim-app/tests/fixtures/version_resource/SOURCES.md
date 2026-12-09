# Test inputs of `tests/version_resource.rs`: sources

Two files, both text written for the test: no picture of anything, and no
data of any person.

| File | Made by | What it is |
| --- | --- | --- |
| `version.rc` | Written by hand | A resource script of one VERSIONINFO block: FILEVERSION and PRODUCTVERSION 1,2,34,0, FILEFLAGSMASK 0x3fL, FILEFLAGS 0, FILEOS 0x40004L, FILETYPE 0x1L, FILESUBTYPE 0; a block "040904B0" with CompanyName "Netwalk Studio", FileDescription "Garim", FileVersion "1.2.34", InternalName "garim-app", LegalCopyright "Copyright © 2026 Netwalk Studio. GPL-3.0-or-later.", OriginalFilename "garim-app.exe", ProductName "Garim", ProductVersion "1.2.34"; and Translation 0x409, 1200. The version text "1.2.34" was chosen so that the last string needs padding. The file is UTF-16 little-endian with a byte order mark and CRLF line ends, so that the copyright sign is one code unit nobody can read in another code page |
| `version.res` | Microsoft's resource compiler, from `version.rc` | The compiled resource file the test compares the build script's writer with, byte for byte |

## How they were made

- `version.res`: Microsoft's resource compiler, run once on 2026-12-09 on
  Windows 11 ARM64 build 26300, as
  `rc.exe /l 0x409 /fo version.res version.rc`. The compiler: Windows SDK
  10.0.26100.0, `bin\10.0.26100.0\arm64\rc.exe`, file version
  10.0.26100.9457, banner "Microsoft (R) Windows (R) Resource Compiler
  Version 10.0.10011.16384".
- `version.res` holds nothing but what the compiler derived from
  `version.rc`: its bytes were checked and hold no path, user name or
  timestamp.
- SHA-256 (the bytes are kept on every OS by `.gitattributes`):
  `version.rc` `5719bf510f2c6443215bd95ab291467a02d9e79f84a3617fab037f77fd517b00`
  (1390 bytes);
  `version.res` `96232beada0fdfdfbdb1cc53414781dde8281fc653cef658b67a4803d1274dc9`
  (804 bytes).

## What a change costs

The strings of `build_version_res.rs` are the strings of `version.rc`.
Any change of one of them (or of the layout, the flags or the language)
needs `version.rc` edited to match and `version.res` compiled again with
the command above, on a Windows machine with the SDK, and the hashes
here updated.
