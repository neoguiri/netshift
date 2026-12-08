<div align="center">

<img src="assets/netshift.png" width="96" alt="Logo NetShift">

# NetShift 2 (Rust)

**Changer la configuration IP de ses cartes réseau Windows en un clic, avec des presets,
un retour arrière, des VPN et les outils réseau du quotidien.**

</div>

---

NetShift 2 est la réécriture en Rust de NetShift 1.5 (Python / CustomTkinter). Les fonctions sont les
mêmes. Ce qui change :

- **un seul `.exe` autonome** d'environ 7 Mo (x64 et ARM64) : ni Python, ni DLL, ni redistribuable VC++ ;
- démarrage quasi instantané, interface fluide (egui), mémoire réduite ;
- **mêmes fichiers de données** : `presets.json`, `history.json` et `settings.json` de la 1.x sont relus
  tels quels, la taille et la position de la fenêtre comprises ;
- le même installeur (même `AppId`) : NetShift 2 remplace la 1.x proprement.

## Fonctionnalités

- **Cartes réseau** : liste en direct (état, IP, DHCP/fixe, APIPA), filtres par type (Ethernet, Wi-Fi,
  VPN, Bluetooth, mobile, virtuelles), actualisation auto toutes les 5 s, activer/désactiver, renommer,
  MTU, renouveler/libérer le DHCP.
- **Configuration** : actuelle et nouvelle côte à côte, DHCP ou IP fixe, masque `255.255.255.0` ou `/24`,
  IP secondaires, DNS manuels ou publics, **IPv6** (inchangé / auto / statique / désactivé), métrique,
  suffixe DNS, validation en direct, confirmation puis ping de vérification de la passerelle.
- **Presets** : création, édition, duplication, ordre, recherche, notes, carte par défaut,
  import/export JSON, application en double-clic.
- **VPN Windows** : liste, création, modification, renommage, suppression (IKEv2, SSTP, L2TP/IPsec, PPTP),
  split tunneling, connexion avec identifiants mémorisés ou ponctuels, erreurs `rasdial` expliquées.
- **Zone de notification** : ouvrir, appliquer un preset en deux clics, état des cartes,
  « fermer = réduire », notifications Windows.
- **Historique** : annuler le dernier changement, restaurer l'avant, réappliquer ; journal exportable.
- **Outils** (natifs, sans console) : ping, traceroute, scan réseau ICMP + ARP avec fabricant (base IEEE
  embarquée), test de ports TCP, capture de paquets IPv4 avec filtres, détail, hexdump, statistiques,
  lecture `.pcap`/`.pcapng`, export et lancement de Wireshark, DNS/nslookup, calculatrice de sous-réseau,
  IP publique, commandes système (ipconfig, arp, route, netstat…).
- **Interface** : thème clair / sombre / auto, français / anglais, raccourcis F5, Ctrl+Entrée, Ctrl+F.

## Droits administrateur

Au lancement, NetShift demande l'élévation (UAC). Si elle est refusée, l'application s'ouvre en
**lecture seule** : consultation, outils et presets restent disponibles, et un bouton permet de relancer
en administrateur. Options de ligne de commande : `--no-elevate` (ne pas demander l'élévation),
`--elevated` (usage interne).

## Données

| Mode | Emplacement |
|---|---|
| Installé (via l'installeur) | `%APPDATA%\NetShift\` |
| Portable (exe seul) | dossier `data\` à côté de l'exe (sinon `%APPDATA%\NetShift\` s'il n'est pas accessible en écriture) |

La langue peut être forcée avec la variable d'environnement `NETSHIFT_LANG=fr` ou `en`.

## Compiler

Prérequis : Windows 10/11, [Rust](https://rustup.rs) (MSVC) et les Build Tools de Visual Studio
(« Développement Desktop en C++ »). Inno Setup 6 est facultatif (installeur).

```bat
build.bat
```

Ce script produit `dist\NetShift-x64.exe`, `dist\NetShift-arm64.exe` (si la cible ARM64 est installée)
et `dist\NetShift-Setup-<version>.exe` (si Inno Setup est présent).

En développement :

```bat
cargo run -- --no-elevate     :: lancement en lecture seule, avec console de débogage
cargo test                    :: tests unitaires
cargo build --release --target x86_64-pc-windows-msvc
```

## Structure

| Fichier | Rôle |
|---|---|
| `src/main.rs` | démarrage : élévation, langue, fenêtre |
| `src/netbackend.rs` | lecture des cartes (PowerShell) et application des configurations (netsh / PowerShell) |
| `src/exec.rs` | processus cachés, session PowerShell persistante, UAC |
| `src/nettools.rs` | ping/ARP natifs (IP Helper), scans, ports, DNS, calculs de sous-réseau |
| `src/capture.rs` | socket brut `SIO_RCVALL`, décodage, filtres, pcap/pcapng, Wireshark |
| `src/vpn.rs` | VPN Windows (`*-VpnConnection`, `rasdial`) |
| `src/store.rs` | presets, historique, réglages (JSON compatible 1.x) |
| `src/i18n.rs` | traductions (`locales/en.json`, format Python `{0:.1f}` conservé) |
| `src/tray.rs` | icône de la zone de notification (Win32 `Shell_NotifyIcon`) |
| `src/ui/` | interface egui : fenêtre principale, éditeur, outils, capture, VPN |
| `build.rs`, `resources/` | icône, manifeste (DPI, contrôles communs) et version intégrés à l'exe |
| `installer/netshift.iss` | installeur Inno Setup (x64 et ARM64) |

## Licence

MIT, voir [LICENSE](LICENSE).
