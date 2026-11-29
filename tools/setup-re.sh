#!/usr/bin/env bash
# Builds the local reverse-engineering environment from the player's RISING.EXE (docs/HOWTO.md):
# downloads pinned Ghidra and JDK releases, creates and analyses the Ghidra project, exports the
# decompilation and checks inventory/functions.csv against it. Safe to run again.
#
#   tools/setup-re.sh [--inventory] [--reanalyze]
#
#   --inventory   rewrite inventory/{functions,coverage,globals}.csv from the export (status, batch,
#                 name, rust, subsystem and notes columns are kept)
#   --reanalyze   throw the Ghidra project away and analyse the exe again
#
#   RL_INSTALL    the INSTALHD folder (default: <repo>/original/INSTALHD)
#   RL_LOCAL      where everything derived goes (default: <repo>/local, which is git-ignored)
#
# Linux x86_64 only (on Windows, use WSL2): the Ghidra release ships no decompiler for macOS or ARM.
set -euo pipefail

ghidra_version=12.1.4
ghidra_dir_name=ghidra_${ghidra_version}_PUBLIC
ghidra_zip=${ghidra_dir_name}_20260921.zip
ghidra_url=https://github.com/NationalSecurityAgency/ghidra/releases/download/Ghidra_${ghidra_version}_build/$ghidra_zip
# From the release notes of that tag.
ghidra_sha256=ddac49f903da9d5bac833e5cc79395098b9c33cfd3279be5f31bd00387d2d4db

jdk_dir_name=jdk-21.0.12.1+1
jdk_tar=OpenJDK21U-jdk_x64_linux_hotspot_21.0.12.1_1.tar.gz
jdk_url=https://github.com/adoptium/temurin21-binaries/releases/download/jdk-21.0.12.1%2B1/$jdk_tar
# From the .sha256.txt file published next to the archive.
jdk_sha256=ce79869e1307ed8ee1e2baa86a412b1eb5b75d10a01006d788a6f968bcfaee94

# RISING.EXE of the PT-BR release. Every address in the repository assumes this build.
exe_sha1=741fbeea594be19527a647e99bf017c99f2777d1

die() {
    echo "setup-re: $*" >&2
    exit 1
}
say() { echo "setup-re: $*"; }

update_inventory=0
reanalyze=0
for arg in "$@"; do
    case $arg in
        --inventory) update_inventory=1 ;;
        --reanalyze) reanalyze=1 ;;
        -h | --help)
            sed -n '2,/^set -euo/{/^set -euo/d;s/^# \{0,1\}//;p}' "$0"
            exit 0
            ;;
        *) die "unknown argument: $arg (see --help)" ;;
    esac
done

[[ $(uname -s) == Linux && $(uname -m) == x86_64 ]] ||
    die "only Linux x86_64 is supported (on Windows, use WSL2); see docs/HOWTO.md"
for tool in curl unzip tar sha1sum sha256sum python3; do
    command -v "$tool" >/dev/null || die "'$tool' is not installed"
done

repo=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
install=${RL_INSTALL:-$repo/original/INSTALHD}
local_dir=${RL_LOCAL:-$repo/local}
[[ -d $install ]] || die "no such folder: $install (set RL_INSTALL to the INSTALHD folder)"
install=$(cd "$install" && pwd)

exe=
for f in "$install"/*; do
    name=${f##*/}
    if [[ ${name,,} == rising.exe && -f $f ]]; then exe=$f; fi
done
[[ -n $exe ]] || die "RISING.EXE not found in $install"
actual=$(sha1sum <"$exe" | cut -d' ' -f1)
[[ $actual == "$exe_sha1" ]] ||
    die "$exe has SHA-1 $actual, expected $exe_sha1 (the PT-BR release, see docs/HOWTO.md)"

# Ghidra refuses project paths with a hidden directory in them. Check before creating anything.
local_dir=$(realpath -m "$local_dir")
[[ $local_dir != */.* ]] ||
    die "Ghidra cannot keep a project under a hidden directory ($local_dir); set RL_LOCAL to another folder"

tools_dir=$local_dir/tools
project_dir=$local_dir/ghidra
mkdir -p "$tools_dir/downloads" "$project_dir"

tmp=$(mktemp -d "$local_dir/setup-tmp.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# fetch <url> <sha256> <destination>: download unless a verified copy is already there.
fetch() {
    local url=$1 sha=$2 dest=$3
    if [[ -f $dest ]] && echo "$sha  $dest" | sha256sum --check --status; then
        return
    fi
    say "downloading $url"
    curl --fail --location --retry 3 --proto '=https' --output "$dest.part" "$url"
    echo "$sha  $dest.part" | sha256sum --check --status || {
        rm -f "$dest.part"
        die "checksum mismatch for $url"
    }
    mv "$dest.part" "$dest"
}

# A tool directory only appears once it is completely unpacked.
ghidra=$tools_dir/$ghidra_dir_name
if [[ ! -d $ghidra ]]; then
    fetch "$ghidra_url" "$ghidra_sha256" "$tools_dir/downloads/$ghidra_zip"
    say "unpacking Ghidra $ghidra_version"
    unzip -q "$tools_dir/downloads/$ghidra_zip" -d "$tmp/ghidra"
    mv "$tmp/ghidra/$ghidra_dir_name" "$ghidra"
    rm "$tools_dir/downloads/$ghidra_zip"
fi
jdk=$tools_dir/$jdk_dir_name
if [[ ! -d $jdk ]]; then
    fetch "$jdk_url" "$jdk_sha256" "$tools_dir/downloads/$jdk_tar"
    say "unpacking the JDK"
    mkdir "$tmp/jdk"
    tar -xzf "$tools_dir/downloads/$jdk_tar" -C "$tmp/jdk"
    mv "$tmp/jdk/$jdk_dir_name" "$jdk"
    rm "$tools_dir/downloads/$jdk_tar"
fi

# Use the local JDK and keep Ghidra's settings and caches out of the home directory.
export JAVA_HOME=$jdk
export PATH=$jdk/bin:$PATH
export XDG_CONFIG_HOME=$project_dir/user/config
export XDG_CACHE_HOME=$project_dir/user/cache
mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME"
sed -i "s|^JAVA_HOME_OVERRIDE=.*|JAVA_HOME_OVERRIDE=$jdk|" "$ghidra/support/launch.properties"

# analyzeHeadless can exit with 0 when an import or a script fails, so the log is checked too.
headless() {
    local log=$1
    shift
    "$ghidra/support/analyzeHeadless" "$project_dir" rl "$@" </dev/null >"$log" 2>&1 ||
        die "Ghidra failed, see $log"
    if grep -qE 'REPORT SCRIPT ERROR|SCRIPT ERROR:|REPORT: (Import|Save|Analysis|Post-analysis) failed' "$log"; then
        die "Ghidra reported an error, see $log"
    fi
}

# The stamp says which exe and Ghidra the project was completely analysed with.
stamp=$project_dir/analyzed.stamp
wanted="$exe_sha1 $ghidra_version"
if ((reanalyze)) || [[ ! -f $stamp || $(<"$stamp") != "$wanted" ||
    ! -f $project_dir/rl.gpr || ! -d $project_dir/rl.rep ]]; then
    say "importing and analysing RISING.EXE (a few minutes)"
    rm -rf "$stamp" "$project_dir/rl.gpr" "$project_dir/rl.rep" "$project_dir/rl.lock" "$project_dir/rl.lock~"
    headless "$project_dir/analyze.log" -import "$exe"
    grep -q 'REPORT: Import succeeded' "$project_dir/analyze.log" ||
        die "import failed, see $project_dir/analyze.log"
    echo "$wanted" >"$stamp"
else
    say "Ghidra project is up to date"
fi

python3 -c 'import capstone' 2>/dev/null || die "the inventory needs capstone: pip install --user capstone"

# Pass 1: Ghidra's own functions. tools/inventory.py disassembles the exe, finds the entries Ghidra
# missed (unreferenced code, code after inline data) and writes them to extra-entries.txt. Pass 2
# creates those in memory (the project stays as analysed), pushes the names and notes of
# inventory/{functions,globals}.csv into the program (ImportNames.java, in memory too) and exports the
# JSON, the C and the disassembly listing that `rl-tool slice` reads.
say "exporting Ghidra's functions"
headless "$project_dir/export.log" -process "${exe##*/}" -noanalysis -readOnly \
    -scriptPath "$repo/tools/ghidra" -postScript ExportInventory.java "$tmp/decomp0.json"
(cd "$repo" && python3 -P tools/inventory.py "$exe" "$tmp/decomp0.json" --extra="$tmp/extra-entries.txt") >/dev/null
say "$(wc -l <"$tmp/extra-entries.txt") function entries found outside Ghidra's analysis"
say "exporting the decompilation and the inventory"
headless "$project_dir/export.log" -process "${exe##*/}" -noanalysis -readOnly \
    -scriptPath "$repo/tools/ghidra" -postScript ExportInventory.java "$tmp/decomp.json" "$tmp/extra-entries.txt" \
    -postScript ImportNames.java "$repo/inventory/functions.csv" "$repo/inventory/globals.csv" \
    -postScript ExportDecomp.java "$tmp/decomp.c" -postScript ExportListing.java "$tmp/disasm.txt"
grep -q '^// ==== ' "$tmp/decomp.c" 2>/dev/null || die "export produced nothing, see $project_dir/export.log"
[[ -s $tmp/disasm.txt ]] || die "the listing export produced nothing, see $project_dir/export.log"
mv "$tmp/decomp.c" "$local_dir/decomp.c"
mv "$tmp/decomp.json" "$local_dir/decomp.json"
mv "$tmp/disasm.txt" "$local_dir/disasm.txt"
mv "$tmp/extra-entries.txt" "$local_dir/extra-entries.txt"
say "wrote $local_dir/decomp.c, decomp.json and disasm.txt ($(grep -c '^// ==== ' "$local_dir/decomp.c") functions)"
say "$(grep -o 'ImportNames: [^(]*' "$project_dir/export.log" | tail -1)"

# The inventory: functions.csv, coverage.csv and the refs column of globals.csv.
mkdir "$tmp/inv"
cp "$repo/inventory/globals.csv" "$tmp/inv/"
(cd "$repo" && python3 -P tools/inventory.py "$exe" "$local_dir/decomp.json" --keep=inventory/functions.csv \
    --out="$tmp/inv" --extra="$tmp/extra2.txt" --report="$local_dir/inventory-report.txt") >/dev/null
[[ ! -s $tmp/extra2.txt ]] || die "the second pass still finds new entries; see $local_dir/inventory-report.txt"
same=1
for f in functions.csv coverage.csv globals.csv; do
    cmp -s "$tmp/inv/$f" "$repo/inventory/$f" || same=0
done
if ((same)); then
    say "inventory/ matches the export"
elif ((update_inventory)); then
    cp "$tmp/inv/functions.csv" "$tmp/inv/coverage.csv" "$tmp/inv/globals.csv" "$repo/inventory/"
    say "rewrote inventory/{functions,coverage,globals}.csv; review the diff before committing"
else
    mkdir -p "$local_dir/inventory.new"
    cp "$tmp/inv/"*.csv "$local_dir/inventory.new/"
    say "inventory/ differs from the export: compare it with $local_dir/inventory.new/," \
        "then run with --inventory to accept it"
fi
say "summary in $local_dir/inventory-report.txt"
