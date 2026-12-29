#!/bin/bash
# Stands in for XBPS, sudo, Flatpak, mise and curl. $FAKE holds what is "installed".
tool=${0##*/}
echo "$tool $*" >>"$FAKE/log"
if [ "$tool" = sudo ]; then
	case $1 in
	-*) [ ! -e "$FAKE/no-password" ]; exit ;;
	esac
	while [ "$1" = stdbuf ] || [ "$1" = -oL ]; do shift; done
	case $1 in xbps-* | toren) exec "$@" ;; esac
	exit 0
fi
if [ "$tool" = curl ]; then
	for a; do last=$a; done
	sed -n 's/^output = "\(.*\)"$/\1/p' "$last" | while read -r f; do
		case $f in
		*.sig2) echo sig >"$f" ;;
		*) head -c 1000 /dev/zero >"$f" ;;
		esac
	done
	exit 0
fi
if [ "$tool" = mise ]; then exit 0; fi
if [ "$tool" = flatpak ]; then
	case $1 in
	list) cat "$FAKE/apps" ;;
	search) printf 'org.fake.Paint\tPaint\t2.0\tDraw pictures\n' ;;
	remote-info) [ "${4}" = org.fake.Paint ] || [ "${4}" = com.spotify.Client ] && printf '  Version: 2.0\nDownload Size: 9 MB\nInstalled Size: 20 MB\n' ;;
	install) printf '%s\tPaint\t2.0\tuser\n' "${@: -1}" >>"$FAKE/apps" ;;
	uninstall) grep -v "^${@: -1}" "$FAKE/apps" >"$FAKE/a"; mv "$FAKE/a" "$FAKE/apps" ;;
	remote-ls) cat "$FAKE/app-updates" 2>/dev/null ;;
	esac
	exit
fi
[ -e "$FAKE/says-$tool" ] && [[ " $* " != *" -n "* ]] && { cat "$FAKE/says-$tool" >&2; [ -e "$FAKE/once" ] && rm "$FAKE/says-$tool"; exit 1; }
repo=https://repo.invalid/voidlinux
flags=" " names=()
while [ $# -gt 0 ]; do
	case $1 in
	-r | -m | -p | -g) flags+="$1 "; [ "$1" = -r ] || flags+="$2 "; shift ;;
	-s) flags+="-s "; shift ;;
	-*) flags+="$1 " ;;
	*) names+=("$1") ;;
	esac
	shift
done
has() { [[ $flags == *" $1 "* ]]; }
version() { awk -v n="$1" '$1==n{print $2}' "$2"; }
list=$FAKE/root/var/db/xbps/https___repo_invalid_voidlinux/x86_64-repodata
case $tool in
xbps-query)
	n=${names[0]}
	if has -L; then grep -qs bad "$list" && echo "-1 $repo (RSA maybe-signed)" || echo "9 $repo (RSA signed)"
	elif has -s; then awk '{print "[-] " $1 "-" $2 "  About " $1}' "$FAKE/repo"
	elif has -l; then awk '{print "ii " $1 "-" $2 "  About " $1}' "$FAKE/installed"
	elif has -m; then awk '$3=="manual"{print $1 "-" $2}' "$FAKE/installed"
	elif has -H; then cat "$FAKE/held" 2>/dev/null
	elif has -X; then grep " needs $n\$" "$FAKE/deps" | sed 's/ needs.*/-1_1/'
	elif has -o; then echo "$n" | grep -q libnew && echo "lib-1_1: $n (regular file)"
	else
		f=$FAKE/installed; has -R && f=$FAKE/repo
		v=$(version "$n" "$f"); [ -n "$v" ] || exit 2
		if has -p; then has pkgver && echo "$n-$v"; has automatic-install && ! grep -q "^$n .* manual" "$f" && echo yes
		else printf 'pkgname: %s\npkgver: %s-%s\nshort_desc: About it\nrepository: %s\n' "$n" "$n" "$v" "$repo"; fi
	fi
	exit 0 ;;
xbps-install)
	# like the real one: a list that is there is not fetched again
	has -S && ! has -n && [ -d "${list%/*}" ] && [ ! -e "$list" ] && echo good >"$list"
	[ -e "$FAKE/waiting" ] && has -u && ! [ -s "$FAKE/held" ] && { cat "$FAKE/waiting" >&2; plan=1; }
	todo=()
	if has -u; then
		while read -r n v _; do new=$(version "$n" "$FAKE/repo"); [ -n "$new" ] && [ "$new" != "$v" ] && ! grep -qx "$n" "$FAKE/held" 2>/dev/null && todo+=("$n $new update"); done <"$FAKE/installed"
	else
		for n in "${names[@]}"; do
			v=$(version "$n" "$FAKE/repo"); [ -n "$v" ] || { echo "ERROR: Package '$n' not found in repository pool." >&2; exit 2; }
			for d in $(sed -n "s/^$n needs //p" "$FAKE/deps"); do [ -n "$(version "$d" "$FAKE/installed")" ] || todo+=("$d $(version "$d" "$FAKE/repo") install"); done
			if has -f; then todo+=("$n $v reinstall"); else todo+=("$n $v install"); fi
		done
	fi
	if has -n; then for t in "${todo[@]}"; do set -- $t; echo "$1-$2 $3 x86_64 $repo 5000 1000"; done; exit ${plan:-0}; fi
	[ -n "$plan" ] && exit 8
	has -D && exit 0
	for t in "${todo[@]}"; do
		set -- $t; why=auto; [[ " ${names[*]} " == *" $1 "* ]] && why=manual
		grep -v "^$1 " "$FAKE/installed" >"$FAKE/i"; echo "$1 $2 $why" >>"$FAKE/i"; mv "$FAKE/i" "$FAKE/installed"
		echo "$1-$2: unpacking ..."
	done
	exit 0 ;;
xbps-remove)
	has -o && for n in $(cat "$FAKE/orphans" 2>/dev/null); do names+=("$n"); done
	bad=
	for n in "${names[@]}"; do for by in $(sed -n "s/ needs $n\$//p" "$FAKE/deps"); do
		[ -n "$(version "$by" "$FAKE/installed")" ] && [[ " ${names[*]} " != *" $by "* ]] && { echo "$n-1_1 in transaction breaks installed pkg \`$by-1_1'"; bad=1; }
	done; done
	[ -n "$bad" ] && ! has -o && exit 19
	for n in "${names[@]}"; do
		if has -n; then echo "$n-$(version "$n" "$FAKE/installed") remove x86_64 $repo 5000 1000"
		else grep -v "^$n " "$FAKE/installed" >"$FAKE/i"; mv "$FAKE/i" "$FAKE/installed"; fi
	done
	exit 0 ;;
xbps-pkgdb)
	if has unhold; then : >"$FAKE/held"; elif has hold; then printf '%s\n' "${names[@]}" >"$FAKE/held"; fi
	exit 0 ;;
esac
