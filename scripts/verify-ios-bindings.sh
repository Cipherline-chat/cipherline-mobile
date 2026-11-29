#!/usr/bin/env bash
# Verify the generated Swift bindings are complete and consistent with the Rust source and the built libs.
#   verify-ios-bindings.sh <cl_ffi.swift> <lib> [<lib> ...]     (libs: host .dylib and/or iOS .a files)
# Catches stale cargo artifacts BEFORE the Swift compile turns them into "cannot find type 'X' in scope":
#  1. every uniffi Record/Enum/Error/Object/callback trait and every free #[uniffi::export] fn declared
#     in core/cl-ffi/src must be present in the Swift file (source vs. generated bindings);
#  2. the uniffi_cl_ffi_checksum_* symbols of EVERY lib must match the set the Swift file references
#    (host dylib via nm, both ways; iOS .a via a string-table lookup, Swift ⊆ lib) (stale device/sim .a vs. the host dylib the bindgen read).
set -euo pipefail
cd "$(dirname "$0")/.."
SWIFT="${1:?usage: $0 <cl_ffi.swift> <lib>...}"; shift
SRC=core/cl-ffi/src
fail() { echo "verify-ios-bindings: FAILED: $*" >&2
  echo "  Cause: stale cargo artifacts (shared/old target dir). Fix: cargo clean --release -p cl-ffi -p cl-sync -p cl-store" >&2
  echo "  (for host and each --target), or delete this checkout's target/, then rebuild." >&2; exit 1; }
[ -s "$SWIFT" ] || fail "$SWIFT missing or empty"

# --- 1. source names -> Swift ---------------------------------------------------------------------
# Emits "T <Name>" for exported types and "F <swiftCamelName>" for free exported functions.
names=$(find "$SRC" -name '*.rs' ! -path '*/bin/*' -print0 | xargs -0 awk '
  function camel(s,  n,a,i,r) { n=split(s,a,"_"); r=a[1]; for(i=2;i<=n;i++) r=r toupper(substr(a[i],1,1)) substr(a[i],2); return r }
  /^[ \t]*#\[derive\(.*uniffi::(Record|Enum|Object|Error)/ { want="T"; next }
  /^[ \t]*#\[uniffi::export/ { want=($0 ~ /callback_interface/) ? "C" : "E"; next }
  /^[ \t]*#\[/ { next }
  /^[ \t]*\/\/\// { next }
  want!="" {
    line=$0
    if (want=="T" && match(line,/(struct|enum)[ \t]+[A-Za-z0-9_]+/)) { split(substr(line,RSTART,RLENGTH),w," "); print "T " w[2] }
    else if (want=="C" && match(line,/trait[ \t]+[A-Za-z0-9_]+/)) { split(substr(line,RSTART,RLENGTH),w," "); print "T " w[2] }
    else if (want=="E" && line ~ /^pub (async )?fn /) { sub(/^pub (async )?fn /,"",line); sub(/[^A-Za-z0-9_].*/,"",line); print "F " camel(line) }
    want=""
  }' | sort -u)
[ -n "$names" ] || fail "found no uniffi exports in $SRC (extractor broken?)"
missing=""; n=0
while read -r kind name; do
  n=$((n+1))
  if [ "$kind" = T ]; then grep -Eq "(struct|enum|class|protocol) ${name}(Protocol)?([^A-Za-z0-9_]|$)" "$SWIFT" || missing="$missing $name"
  else grep -Eq "func ${name}\(" "$SWIFT" || missing="$missing ${name}()"; fi
done <<< "$names"
[ -z "$missing" ] || fail "$SWIFT lacks ${missing# } (declared in $SRC but absent from the generated Swift; host dylib is stale)"

# --- 2. checksum symbol parity between Swift and every lib ----------------------------------------
swsyms=$(grep -o 'uniffi_cl_ffi_checksum_[A-Za-z0-9_]*' "$SWIFT" | sort -u)
[ -n "$swsyms" ] || fail "no uniffi checksum symbols in $SWIFT"
want=$(echo "$swsyms" | wc -l | tr -d ' ')
swf=$(mktemp); echo "$swsyms" > "$swf"; trap 'rm -f "$swf"' EXIT
for lib in "$@"; do
  [ -f "$lib" ] || fail "$lib not found"
  case "$lib" in
    *.a)  # thin-LTO staticlib members are LLVM bitcode that Apple's nm cannot read and the symbol names sit
          # concatenated in a string table, so split that table on the symbol prefix and look each Swift-referenced
          # symbol up (exact match; prefix-of-another symbols are not mistaken for present). Swift subset of lib.
          strings -a "$lib" | grep -F uniffi_cl_ffi_checksum_ | python3 -I -c '
import sys
P="uniffi_cl_ffi_checksum_"
want=[l.strip()[len(P):] for l in open(sys.argv[1]) if l.strip()]
tails=set(); loose=[]
for line in sys.stdin:
    for t in line.rstrip("\n").split(P)[1:]:
        (tails.add(t) if t.endswith("_") else loose.append(t))
miss=[w for w in want if (w+"_") not in tails and not any(l.startswith(w) for l in loose)]
if miss: print(len(miss), "missing, e.g.", P+miss[0]); sys.exit(1)
' "$swf" > "$swf.out" 2>&1 || fail "$lib lacks exported API symbols that $SWIFT references: $(cat "$swf.out") (stale static lib)"; rm -f "$swf.out" ;;
    *)    libsyms=$(nm -gU "$lib" 2>/dev/null | grep -o 'uniffi_cl_ffi_checksum_[A-Za-z0-9_]*' | sort -u || true)
          [ -n "$libsyms" ] || fail "$lib exports no uniffi checksum symbols"
          d=$(comm -3 "$swf" <(echo "$libsyms") | head -5 | tr -s '\t\n' ' ')
          [ -z "$d" ] || fail "$lib and $SWIFT disagree on exported API (e.g. $d)" ;;
  esac
done
echo "verify-ios-bindings: OK ($n source exports present in Swift; $want checksum symbols match in $# lib(s))"
