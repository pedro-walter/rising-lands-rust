#!/usr/bin/env bash
# Packs the local fixtures (derived from the original exe, never committed) into one zstd tar per
# function directory plus a manifest, and checks such an archive by reading it back.
#   tools/oracle-archive.sh [--src DIR] [--out DIR]   pack (defaults: local/fixtures, local/oracle-archive)
#   tools/oracle-archive.sh --verify [DIR]            check every archive against MANIFEST.tsv (also DIR/extra/*)
# Extra sets: tools/oracle-archive.sh --src local/fixtures-X --out local/oracle-archive/extra/fixtures-X
# Never touches the source. See docs/ORACLE.md.
set -euo pipefail
root="$(git rev-parse --show-toplevel)"
src="$root/local/fixtures"
out="$root/local/oracle-archive"
mode=pack
while [ $# -gt 0 ]; do
    case "$1" in
        --src) src="$2"; shift 2 ;;
        --out) out="$2"; shift 2 ;;
        --verify) mode=verify; if [ $# -gt 1 ] && [ "${2#--}" = "$2" ]; then out="$2"; shift; fi; shift ;;
        *) echo "usage: $0 [--src DIR] [--out DIR] | --verify [DIR]" >&2; exit 2 ;;
    esac
done
tarflags=(--sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner --format=posix --pax-option=delete=atime,delete=ctime)

if [ "$mode" = pack ]; then
    [ -d "$src" ] || { echo "no source $src" >&2; exit 1; }
    mkdir -p "$out"
    tmp="$out/MANIFEST.tsv.tmp"
    printf '#commit\t%s\n#date\t%s\n#columns\tdir\tfiles\ttar_sha256\tarchive_sha256\tarchive_bytes\n' \
        "$(git -C "$root" rev-parse HEAD)" "$(date -u +%FT%TZ)" > "$tmp"
    for d in "$src"/*/; do
        name="$(basename "$d")"
        n="$(find "$d" -type f | wc -l)"
        # the tar stream is hashed on its way into zstd, so the hash is of the source, not of the archive
        tarsha="$( { tar "${tarflags[@]}" -C "$src" -cf - "$name" | tee >(zstd -q -T1 -10 -o "$out/$name.tar.zst" -f) | sha256sum | cut -d' ' -f1; } )"
        wait
        asha="$(sha256sum "$out/$name.tar.zst" | cut -d' ' -f1)"
        printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$n" "$tarsha" "$asha" "$(stat -c %s "$out/$name.tar.zst")" >> "$tmp"
    done
    mv "$tmp" "$out/MANIFEST.tsv"
    echo "packed $(grep -vc '^#' "$out/MANIFEST.tsv") directories into $out"
    exit 0
fi

# verify: the archive and every archive under extra/ (fixtures kept in other local directories, see docs/ORACLE.md)
if [ -z "${ORACLE_VERIFY_ONE:-}" ]; then
    rc=0
    for d in "$out" "$out"/extra/*/; do
        [ -f "$d/MANIFEST.tsv" ] || continue
        ORACLE_VERIFY_ONE=1 "$0" --verify "$d" || rc=1
    done
    exit $rc
fi
man="$out/MANIFEST.tsv"
[ -f "$man" ] || { echo "no manifest in $out" >&2; exit 1; }
bad=0; dirs=0; files=0
while IFS=$'\t' read -r name n tarsha asha bytes; do
    case "$name" in '#'*) continue ;; esac
    a="$out/$name.tar.zst"
    if [ ! -f "$a" ]; then echo "MISSING $name"; bad=$((bad+1)); continue; fi
    got_a="$(sha256sum "$a" | cut -d' ' -f1)"
    # decompress, hash the tar stream and count regular files in one pass
    got_t="$( { zstd -dc "$a" | tee >(tar -tvf - | grep -c '^-' > "$out/.count.tmp") | sha256sum | cut -d' ' -f1; } 2>&1 || echo unreadable )"
    wait || true
    got_n="$(cat "$out/.count.tmp" 2>/dev/null || echo 0)"
    if [ "$got_a" != "$asha" ] || [ "$got_t" != "$tarsha" ] || [ "$got_n" != "$n" ]; then
        echo "BAD $name (files $got_n/$n, archive sha $([ "$got_a" = "$asha" ] && echo ok || echo differs), tar sha $([ "$got_t" = "$tarsha" ] && echo ok || echo differs))"
        bad=$((bad+1))
    fi
    dirs=$((dirs+1)); files=$((files+n))
done < "$man"
rm -f "$out/.count.tmp"
extra="$(find "$out" -maxdepth 1 -name '*.tar.zst' | wc -l)"
[ "$extra" -eq "$dirs" ] || { echo "archive has $extra tar files, manifest lists $dirs"; bad=$((bad+1)); }
if [ "$bad" -eq 0 ]; then echo "OK: $dirs directories, $files files verified in $out"; else echo "FAILED: $bad problems"; exit 1; fi
