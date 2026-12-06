<p align="center">
  <img src="resources/icons/io.github.cas8398.GitPanel.svg" width="96" alt="GitPanel">
</p>

<h1 align="center">GitPanel</h1>

<p align="center">
  Source control, without the IDE.
</p>

<p align="center">
  <a href="https://github.com/cas8398/GitPanel/releases/latest">
    <img src="https://img.shields.io/github/v/release/cas8398/GitPanel" alt="Latest release">
  </a>
  <a href="https://github.com/cas8398/GitPanel/releases">
    <img src="https://img.shields.io/github/downloads/cas8398/GitPanel/total" alt="Downloads">
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/github/license/cas8398/GitPanel" alt="License">
  </a>
  <img src="https://img.shields.io/badge/platform-Linux-blue" alt="Linux">
</p>

GitPanel is a lightweight, native Git source control panel for Linux. Built with Rust, GTK4, and system Git.

It brings the everyday source control experience of an IDE into a standalone application, independent of your editor.

![GitPanel Screenshot](resources/Screenshot.png)

## Features

- Repository status and automatic refresh.
- Stage, unstage, and commit changes.
- Staged and unstaged diff viewer.
- Fetch, pull, and push.
- Branch and upstream tracking.
- Multiple repository windows.
- Native GTK4 interface.

No Electron. No embedded browser. No mandatory account.

## Installation

Download the `.deb` package from the [latest release](https://github.com/cas8398/GitPanel/releases/latest).

```sh
sudo apt install ./gitpanel_0.1.0_amd64.deb
```

The initial Debian package is only 362 KB, excluding system dependencies.

## Usage

```sh
gitpanel
gitpanel /path/to/repository
gitpanel --last
gitpanel --recent
gitpanel --help
```

## Build from source

Requires Rust, Git, and GTK4 development libraries.

```sh
git clone https://github.com/cas8398/GitPanel.git
cd GitPanel

cargo build --release --locked
```

Install locally:

```sh
./packaging/install.sh
```

Build a Debian package:

```sh
./packaging/build-deb.sh
```

## License

[MIT License](LICENSE)

Developed by [Cahyanudien Aziz Saputra](https://github.com/cas8398).
