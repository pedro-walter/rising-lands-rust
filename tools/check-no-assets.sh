#!/usr/bin/env bash
# Fails if the repository holds anything that looks like game data or derived code
# (docs/ASSETS_AND_LEGAL.md). Checks tracked files plus untracked files that are not ignored.
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"

max_size=$((1024 * 1024))

# Extensions of game files, converted assets, binaries, dumps and Ghidra output (lower case).
extensions='exe|dll|bin|cue|iso|img|cmp|pie|lzs|lbm|eta|snd|hed|sbl|rul|ini|col|fnt|map|avi|wav|ogg|flac|mp3|raw'
extensions+='|png|bmp|gif|jpg|jpeg|pcx|ico|sav|dmp|dump|asm|lst|gpr|gbf'
# Names of decompiler output, and anything inside a Ghidra project directory.
names='(^|/)([^/]*decomp[^/]*\.(c|h|json|txt))$|\.rep/'

# Magic numbers at offset 0, as hex.
magics=(
    '4d5a:DOS/Windows executable (MZ)'
    '50450000:PE image'
    '7f454c46:ELF executable'
    '506965:PIE screen'
    '4c5a5353:LZS screen'
    '56302e33:ETA map'
    '52494646:RIFF (WAV/AVI)'
    '4f676753:Ogg'
    '664c6143:FLAC'
    '89504e47:PNG'
    '47494638:GIF'
    'ffd8ff:JPEG'
    '464f524d:IFF (LBM)'
    '00ffffffffffffffffffff00:raw CD sector'
    '4d444d50:memory minidump'
)

status=0
fail() {
    echo "check-no-assets: $1: $2" >&2
    status=1
}

count=0
while IFS= read -r -d '' file; do
    [[ -f $file && ! -L $file ]] || continue
    count=$((count + 1))
    lower=$(printf '%s' "$file" | tr '[:upper:]' '[:lower:]')
    # Vendored Unicorn's hand-written setjmp wrapper for Windows (vendor/unicorn-engine-sys).
    [[ $file == vendor/unicorn-engine-sys/qemu/util/setjmp-wrapper-win32.asm ]] && lower=${lower%.asm}.s
    [[ $lower =~ \.($extensions)$ ]] && fail "$file" "forbidden file extension"
    [[ $lower =~ $names ]] && fail "$file" "looks like decompiler or Ghidra output"
    size=$(wc -c <"$file")
    ((size > max_size)) && fail "$file" "larger than 1 MB"
    head=$(head -c 12 "$file" | od -An -v -tx1 | tr -d ' \n')
    for entry in "${magics[@]}"; do
        [[ $head == "${entry%%:*}"* ]] && fail "$file" "magic number of ${entry#*:}"
    done
done < <(git ls-files -z --cached --others --exclude-standard)

((status == 0)) && echo "check-no-assets: $count files OK"
exit $status
