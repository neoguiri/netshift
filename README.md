<div align="center">

<img src="assets/netshift.png" width="96" alt="NetShift logo">

# NetShift 2 (Rust)

**Switch the IP configuration of your Windows network adapters in one click, with presets,
undo, VPN management and everyday network tools.**

[Features](#features) · [Build](#build) · [Version française](README.fr.md)

</div>

---

NetShift 2 is the Rust rewrite of NetShift 1.5 (Python / CustomTkinter), with the same features. What changes:

- **one self-contained `.exe`** of about 7 MB (x64 and ARM64): no Python, no DLLs, no VC++ redistributable;
- near-instant startup, smooth interface (egui), lower memory use;
- **same data files**: `presets.json`, `history.json` and `settings.json` from 1.x are read as they are;
- same installer (same `AppId`): NetShift 2 cleanly replaces 1.x.

## Features

- **Adapters**: live list (state, IP, DHCP/static, APIPA), filters by type (Ethernet, Wi-Fi, VPN, Bluetooth,
  mobile, virtual), auto-refresh every 5 s, enable/disable, rename, MTU, DHCP renew/release.
- **Configuration**: current and new side by side, DHCP or static, mask as `255.255.255.0` or `/24`,
  secondary IPs, manual or public DNS, **IPv6** (unchanged / auto / static / disabled), metric, DNS suffix,
  live validation, confirmation, then a gateway ping to verify.
- **Presets**: create, edit, duplicate, reorder, search, notes, default adapter, JSON import/export,
  double-click to apply.
- **Windows VPN**: list, create, edit, rename, delete (IKEv2, SSTP, L2TP/IPsec, PPTP), split tunneling,
  connect with saved or one-time credentials, `rasdial` errors explained.
- **Notification area**: open, apply a preset in two clicks, adapter status, "close = minimize to tray",
  Windows notifications.
- **History**: undo the last change, restore the previous state, re-apply; exportable log.
- **Tools** (native, no console): ping, traceroute, ICMP + ARP network scan with vendor lookup (embedded IEEE
  registry), TCP port test, IPv4 packet capture with filters, details, hexdump, statistics, `.pcap`/`.pcapng`
  reading, export and Wireshark launch, DNS/nslookup, subnet calculator, public IP, system commands.
- **Interface**: light / dark / auto theme, French / English, shortcuts F5, Ctrl+Enter, Ctrl+F.

## Administrator rights

On startup NetShift asks for elevation (UAC). If refused, it opens in **read-only** mode: viewing, tools and
presets stay available, and a button relaunches it as administrator. Command line: `--no-elevate`.

## Data

Installed: `%APPDATA%\NetShift\`. Portable (exe only): `data\` next to the exe (or `%APPDATA%\NetShift\` if that
folder is not writable). Force the language with `NETSHIFT_LANG=fr` or `en`.

## Build

Requirements: Windows 10/11, [Rust](https://rustup.rs) (MSVC) and the Visual Studio Build Tools
("Desktop development with C++"). Inno Setup 6 is optional (installer).

```bat
build.bat
```

This produces `dist\NetShift-x64.exe`, `dist\NetShift-arm64.exe` (if the ARM64 target is installed) and
`dist\NetShift-Setup-<version>.exe` (if Inno Setup is present). See [CONTRIBUTING.md](CONTRIBUTING.md)
for development.

## License

MIT, see [LICENSE](LICENSE).
