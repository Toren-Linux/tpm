# tpm

The package manager of [Toren Linux](https://github.com/mohitjoer/Toren-Linux): one command for everything you install.

**Beta.** `tpm` decides, explains and asks. [XBPS](https://github.com/void-linux/xbps) and Flatpak underneath do the installing, so every package is still checked against its maker's signature.

```
tpm search video editor     Void, Toren, Flathub and what is installed, best match first
tpm install htop            shows what comes with it and how big it is, then asks
tpm remove htop
tpm update                  packages and Flathub apps, after a snapshot
tpm undo                    takes the last install or removal back
```

`tpm help` lists the rest.

## Instead of XBPS

| XBPS | tpm |
|---|---|
| `xbps-install NAME`, `-Su`, `-f`, `-D` | `install`, `update`, `reinstall`, `download` |
| `xbps-remove NAME`, `-o`, `-O` | `remove`, `clean` |
| `xbps-query -Rs`, `-R`, `-m`, `-f`, `-o`, `-x`, `-X`, `-L` | `search`, `info`, `list`, `files`, `owner`, `needs`, `why`, `sources` |
| `xbps-pkgdb -a`, `-m hold`, `-m unhold`, `-m manual` | `check`, `hold`, `unhold`, `keep` |
| `xbps-reconfigure -f` | `repair` |
| `xbps-alternatives` | `default` |
| anything else | `tpm xbps TOOL ...` |

The tools that build packages (`xbps-create`, `xbps-rindex` and others) have no command of their own here.

## How it behaves

- Nothing is downloaded or changed before you agree. In scripts, `-y` agrees; without it `tpm` changes nothing and ends with an error. `-n` only shows the plan. `-a` shows all rows.
- The plan is XBPS's own dry run.
- When two or more HTTPS packages need fetching, up to 8 are downloaded at once into `~/.cache/toren/tpm` (`$XDG_CACHE_HOME`) and copied into XBPS's folder. XBPS checks the signature of each before it uses it, and fetches what is missing.
- The lists of packages are fetched again when they are over an hour old or something is not found. An update always fetches them.
- When some packages have to wait for others in their source, `update` leaves them out and does the rest. To plan that, it tries the holds on a copy of XBPS's list in the temporary folder, not on the system. What you hold back stays held.
- When XBPS itself has a new version, that is installed first. The other updates are shown, and asked about, after it.
- What the computer needs to start, sign in or install anything cannot be removed, and `clean` leaves it alone.
- When a name is in Void and on Flathub, Void's is taken. A few short names, like `spotify` and `steam`, mean the Flathub app, and a few like `lazygit` and `node` mean `mise` tools. `--from void`, `--from flathub`, `--from mise` or the full id chooses.
- `undo` cannot take an update back: older versions are not kept. It names the snapshot from before it, if there is one.
- The history is in `~/.local/state/toren/tpm` (`$XDG_STATE_HOME`). Changes made without `tpm` are not in it.

## Build and test

```
cargo build --release
cargo test
```

The tests use made-up package tools and change nothing on the computer. To try real installs away from your system, give `tpm` an empty folder with `--root`:

```
mkdir -p /tmp/try/etc/xbps.d /tmp/try/var/db/xbps/keys
cp /var/db/xbps/keys/* /tmp/try/var/db/xbps/keys/
echo 'repository=https://repo-default.voidlinux.org/current' > /tmp/try/etc/xbps.d/00-main.conf
target/release/tpm --root /tmp/try install htop
```

MIT licence.
