# multiup-dump

A lightweight CLI tool that extracts MultiUp download links from encrypted PrivateBin pastes.

Built in Rust for speed, portability, and a tiny footprint (~3.6 MB binary).

## Features

- **PrivateBin Decryption** — Supports v1 and v2 PrivateBin paste formats with optional password protection.
- **Interactive Link Selection** — Custom terminal UI with full keyboard control:
  - `↑`/`↓` or `k`/`j`: Navigate links
  - `Space`: Toggle individual link
  - `a`: Select All / Deselect All
  - `i`: Invert selection
  - `Enter`: Confirm export
  - `Esc`/`q`: Cancel
- **Cross-Platform Clipboard** — Automatically copies selected links to your clipboard (Windows, macOS, Linux, and Termux on Android).
- **Smart File Naming** — Extracts the game name from MultiUp URLs to auto-name your output file.
- **Stdout Mode** — Use `--stdout` to pipe links directly into download managers like `aria2c`.

## Installation

### From source

```bash
git clone https://github.com/YOUR_USERNAME/multiup-dump.git
cd multiup-dump
cargo build --release
```

The binary will be at `target/release/multiup-dump`.

### Cross-compile for Termux (Android)

```bash
rustup target add aarch64-linux-android
cargo build --release --target aarch64-linux-android
```

## Usage

```bash
# Basic usage
multiup-dump "https://paste.example.com/?abc123#fragment"

# With a password-protected paste
multiup-dump "https://paste.example.com/?abc123#fragment" --password mysecret

# Save to a custom file
multiup-dump "https://paste.example.com/?abc123#fragment" --output ~/Downloads/links.txt

# Print to stdout (great for piping)
multiup-dump "https://paste.example.com/?abc123#fragment" --stdout | aria2c -i -
```

## How It Works

1. Fetches the encrypted paste data from the PrivateBin API.
2. Decrypts the content using AES-256-GCM with PBKDF2 key derivation.
3. Extracts all `multiup.org`/`multiup.io`/`multiup.eu` links via regex.
4. Presents an interactive checklist for you to select which links to export.
5. Saves selected links to a `.txt` file in your Documents folder and copies them to clipboard.

## License

MIT
