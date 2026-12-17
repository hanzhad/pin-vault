#!/usr/bin/env bash
# pin-vault v2 portable end-to-end test suite (Linux and macOS).
# Exercises the compiled Rust `pin-vault` binary using a mock PIN_VAULT_WRAP
# outer layer and synthetic test tokens/PINs.
set -u
here=$(cd "$(dirname "$0")/.." && pwd)
PV=${PIN_VAULT_BIN:-$here/target/debug/pin-vault}
INSTALL_LOGON=$here/windows/install-logon-task.ps1
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail=0

ok()  { printf 'ok    %s\n' "$1"; }
bad() { printf 'FAIL  %s\n' "$1"; fail=1; }
NO_PV=0
assert() {
  local l=$1; shift
  if [ "$NO_PV" = 0 ] && [ ! -x "$PV" ]; then
    bad "$l (missing $PV; run: cargo build -p pin-vault-cli --features test-seams --locked)"
    return
  fi
  if "$@" 2>/dev/null; then ok "$l"; else bad "$l"; fi
}

if ! command -v python3 >/dev/null 2>&1; then
  echo "python3 is required to run tests/test-pin-vault.sh" >&2
  exit 2
fi
if ! command -v openssl >/dev/null 2>&1; then
  echo "openssl is required to construct legacy pin-vault1/2/3 fixtures" >&2
  exit 2
fi

if command -v timeout >/dev/null 2>&1; then
  run_timed() { timeout 120 "$@"; }
elif command -v gtimeout >/dev/null 2>&1; then
  run_timed() { gtimeout 120 "$@"; }
else
  run_timed() { "$@"; }
fi

file_mode() {
  [ -e "$1" ] || return 1
  python3 -c 'import os, sys; print(oct(os.stat(sys.argv[1]).st_mode & 0o777)[2:])' "$1" 2>/dev/null
}
b64_file() {
  python3 -c 'import base64, sys; sys.stdout.write(base64.b64encode(open(sys.argv[1], "rb").read()).decode("ascii"))' "$1"
}
b64_str() {
  python3 -c 'import base64, sys; sys.stdout.write(base64.b64encode(sys.argv[1].encode("utf-8")).decode("ascii"))' "$1"
}
file_size() {
  python3 -c 'import os, sys; print(os.path.getsize(sys.argv[1]))' "$1" 2>/dev/null || echo 0
}
flip() {
  python3 -c 'import sys; p=sys.argv[1]; o=int(sys.argv[2]); b=bytearray(open(p,"rb").read()); b[o]^=1; open(p,"wb").write(b)' "$1" "$2"
}
truncate_minus_one() {
  python3 -c 'import sys; d=open(sys.argv[1],"rb").read(); open(sys.argv[2],"wb").write(d[:-1])' "$1" "$2"
}
make_sized_file() {
  python3 -c 'import sys; open(sys.argv[1],"wb").write(sys.argv[3].encode("ascii")*int(sys.argv[2]))' "$1" "$2" "$3"
}
fsum() {
  [ -f "$1" ] || return 1
  python3 -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$1"
}
vault_sum() {
  python3 -c '
import glob, hashlib, os, sys
h = hashlib.sha256()
for p in sorted(glob.glob(os.path.join(sys.argv[1], "*.bin"))):
    h.update(os.path.basename(p).encode("utf-8") + b"\0" + open(p, "rb").read())
print(h.hexdigest())
' "$home"
}

mkdir -p "$tmp/bin" "$tmp/spy"
# Mock outer layer: rotate every byte by 1 (binary-safe, reversible).
# Logs argv and environment to $SPY_LOG when set (using /proc on Linux, ps/env on macOS).
cat >"$tmp/wrap" <<'W'
#!/bin/sh
if [ -n "${SPY_LOG:-}" ]; then
  {
    echo "ARGS:$*"
    env
    if [ -d /proc/$$ ]; then
      tr '\0' '\n' </proc/$$/cmdline 2>/dev/null || true
      tr '\0' '\n' </proc/$$/environ 2>/dev/null || true
    else
      ps -p $$ -o args= 2>/dev/null || true
      ps eww -p $$ 2>/dev/null || true
    fi
  } >>"$SPY_LOG"
fi
case "$1" in
  wrap)   LC_ALL=C tr '\000-\377' '\001-\377\000' ;;
  unwrap) LC_ALL=C tr '\001-\377\000' '\000-\377' ;;
  *) exit 64 ;;
esac
W
chmod +x "$tmp/wrap"

home=$tmp/home
rc=0
fresh() { rm -rf "$home" "$tmp"/got.* "$tmp/ran.log"; : >"$tmp/ran.log"; }

recv_ok() {
  printf '#!/bin/sh\ncat > "%s/got.%s"\necho %s >> "%s/ran.log"\n' "$tmp" "$1" "$1" "$tmp" >"$tmp/bin/r-$1"
  chmod +x "$tmp/bin/r-$1"
}
recv_fail() {
  printf '#!/bin/sh\ncat >/dev/null\necho %s >> "%s/ran.log"\necho "receiver %s refused" >&2\nexit 3\n' "$1" "$tmp" "$1" >"$tmp/bin/r-$1"
  chmod +x "$tmp/bin/r-$1"
}
recv_spy() {
  cat >"$tmp/bin/r-$1" <<S
#!/bin/sh
cat > "$tmp/got.$1"
{
  echo "RECV_ARGS:\$*"
  env
  if [ -d /proc/\$\$ ]; then
    for p in \$\$ \$PPID \$(awk '/^PPid/{print \$2}' /proc/\$PPID/status 2>/dev/null); do
      [ -r "/proc/\$p/cmdline" ] && tr '\0' '\n' <"/proc/\$p/cmdline"
      [ -r "/proc/\$p/environ" ] && tr '\0' '\n' <"/proc/\$p/environ"
    done
  else
    ps -p \$\$ -o args= 2>/dev/null || true
    ps -p "\$PPID" -o args= 2>/dev/null || true
    ps eww -p \$\$ 2>/dev/null || true
    ps eww -p "\$PPID" 2>/dev/null || true
  fi
} >> "$tmp/spy.log"
S
  chmod +x "$tmp/bin/r-$1"
}
recv() { echo "$tmp/bin/r-$1"; }

pv() {
  local in=$1; shift
  printf '%b' "$in" >"$tmp/in"
  PIN_VAULT_HOME=$home PIN_VAULT_WRAP=$tmp/wrap PIN_VAULT_INPUT_FD=7 \
    run_timed "$PV" "$@" 7<"$tmp/in" >"$tmp/out" 2>"$tmp/err" </dev/null
  rc=$?
}
pvs() {
  local in=$1 sf=$2; shift 2
  printf '%b' "$in" >"$tmp/in"
  PIN_VAULT_HOME=$home PIN_VAULT_WRAP=$tmp/wrap PIN_VAULT_INPUT_FD=7 \
    run_timed "$PV" "$@" 7<"$tmp/in" >"$tmp/out" 2>"$tmp/err" <"$sf"
  rc=$?
}
pk() {
  local keys=$1 in=$2; shift 2
  printf '%b' "$keys" >"$tmp/keys"; printf '%b' "$in" >"$tmp/in"
  PIN_VAULT_HOME=$home PIN_VAULT_WRAP=$tmp/wrap PIN_VAULT_INPUT_FD=7 PIN_VAULT_KEY_FD=8 \
    run_timed "$PV" "$@" 7<"$tmp/in" 8<"$tmp/keys" >"$tmp/out" 2>"$tmp/err" </dev/null
  rc=$?
}
out() { cat "$tmp/out" 2>/dev/null; }
errs() { cat "$tmp/err" 2>/dev/null; }
enroll() {
  if ls "$home"/*.bin >/dev/null 2>&1; then pv "$1\n$3\n\n$4\n" add "$2"
  else pv "$1\n$1\n$3\n\n$4\n" add "$2"; fi
}
addn() {
  if ls "$home"/*.bin >/dev/null 2>&1; then pvs "$1\n$3\n$4\n" "$5" add "$2" --stdin
  else pvs "$1\n$1\n$3\n$4\n" "$5" add "$2" --stdin; fi
}
tok() { printf '%s' "$(cat "$tmp/got.$1" 2>/dev/null)"; }
ranlog() { cat "$tmp/ran.log" 2>/dev/null; }

# Verify unwrapped v4 envelope header and KDF params (m_cost_kib, t_cost, p_cost).
check_v4_kdf() {
  local name=$1 exp_m=$2 exp_t=$3 exp_p=$4
  "$tmp/wrap" unwrap <"$home/$name.bin" >"$tmp/env.bin" || return 1
  python3 - "$tmp/env.bin" "$exp_m" "$exp_t" "$exp_p" <<'PY'
import struct, sys
data = open(sys.argv[1], "rb").read()
exp_m, exp_t, exp_p = int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
assert len(data) >= 75, f"envelope too short: {len(data)}"
magic, ver, kdf, m, t, p = struct.unpack("<4sBBIII", data[:18])
assert magic == b"PVLT", magic
assert ver == 4, ver
assert kdf == 1, kdf
assert data[34] == 1, data[34]
assert (m, t, p) == (exp_m, exp_t, exp_p), f"got {(m, t, p)}, expected {(exp_m, exp_t, exp_p)}"
PY
}

# Verify entry is stored as pin-vault4 + schema-2 .meta and returns exact value + note.
is_v4() {
  local name=$1 pin=$2 val_file=$3 exp_note=$4
  "$tmp/wrap" unwrap <"$home/$name.bin" >"$tmp/env.bin" || return 1
  python3 - "$tmp/env.bin" "$home/$name.meta" <<'PY' || return 1
import json, sys
env = open(sys.argv[1], "rb").read()
assert env[:6] == b"PVLT\x04\x01" and len(env) >= 75
meta = json.loads(open(sys.argv[2], "r", encoding="utf-8").read())
assert meta["schema"] == 2 and meta["format"] == "pin-vault4"
PY
  pv "$pin\n" get "$name"
  [ "$rc" -eq 0 ] || return 1
  cmp -s "$tmp/out" "$val_file" || return 1
  if [ -n "$exp_note" ]; then
    python3 - "$tmp/err" "$exp_note" <<'PY' || return 1
import sys
got = open(sys.argv[1], "rb").read()
exp = (sys.argv[2] + "\n").encode("utf-8")
assert got == exp, f"{got!r} != {exp!r}"
PY
  else
    [ ! -s "$tmp/err" ] || return 1
  fi
}

# Legacy v1/v2/v3 record helpers using openssl.
dgst3() { printf '%s\n%s\n%s\n' "$1" "$2" "$3" | openssl dgst -sha256 | awk '{print $NF}'; }
dgst4() { printf '%s\n%s\n%s\n%s\n' "$1" "$2" "$3" "$4" | openssl dgst -sha256 | awk '{print $NF}'; }
seal_raw() {
  mkdir -p "$home"; chmod 0700 "$home"
  openssl enc -e -aes-256-cbc -pbkdf2 -iter "${PIN_VAULT_TEST_ITER:-600000}" -md sha256 -salt -pass fd:3 3< <(printf '%s' "$2") 2>/dev/null \
    | "$tmp/wrap" wrap >"$home/$1.bin"
}
mk_v1() {
  local d; mkdir -p "$home"; chmod 0700 "$home"
  d=$(dgst3 pin-vault1 "$3" "$4")
  printf 'pin-vault1\n%s\n%s\n%s\n' "$3" "$4" "$d" | seal_raw "$1" "$2"
}
mk_v2() {
  local b; b=$(b64_file "$4")
  printf 'pin-vault2\n%s\n%s\n%s\n' "$3" "$b" "$(dgst3 pin-vault2 "$3" "$b")" | seal_raw "$1" "$2"
}
mk_v3() {
  local b n; b=$(b64_file "$4"); n=$(b64_str "$5")
  printf 'pin-vault3\n%s\n%s\n%s\n%s\n' "$3" "$b" "$n" "$(dgst4 pin-vault3 "$3" "$b" "$(b64_str "${6-$5}")")" | seal_raw "$1" "$2"
}
is_legacy_salted() {
  "$tmp/wrap" unwrap <"$home/$1.bin" >"$tmp/leg.bin" || return 1
  python3 - "$tmp/leg.bin" <<'PY'
import sys
d = open(sys.argv[1], "rb").read()
assert d.startswith(b"Salted__")
PY
}

PIN=hunter22
T1=tok-alpha-1111
T2=tok-bravo-2222
T3=tok-charlie-3333
T1F=$tmp/t1.val; printf '%s' "$T1" >"$T1F"
T2F=$tmp/t2.val; printf '%s' "$T2" >"$T2F"
T3F=$tmp/t3.val; printf '%s' "$T3" >"$T3F"
: >"$tmp/empty"

echo "== the tool exists =="
assert "pin-vault is an executable file" test -x "$PV"

echo "== production KDF defaults vs PIN_VAULT_TEST_ITER overrides =="
unset PIN_VAULT_TEST_ITER PIN_VAULT_TEST_KDF
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
assert "prod default: add exits 0" test "$rc" -eq 0 -a -f "$home/gate.bin"
assert "prod default: v4 header uses m=65536 t=3 p=1" check_v4_kdf gate 65536 3 1
pv "$PIN\n" get gate
assert "prod default: get returns token" test "$rc" -eq 0 -a "$(out)" = "$T1"
pv "$PIN\n" unlock gate
assert "prod default: unlock delivers token" test "$rc" -eq 0 -a "$(tok gate)" = "$T1"
mk_v3 legprod $PIN "$(recv gate)" "$T1F" "prod-note"
pv "$PIN\n" get legprod
assert "prod default: legacy pin-vault3 encrypted at iter=600000 opens" test "$rc" -eq 0 -a "$(out)" = "$T1"

for bad_iter in "" "abc" "0" "-5" "999"; do
  fresh; recv_ok gate
  PIN_VAULT_TEST_ITER="$bad_iter" enroll $PIN gate "$(recv gate)" $T1
  assert "invalid PIN_VAULT_TEST_ITER=$bad_iter: falls back to production KDF (65536,3,1)" check_v4_kdf gate 65536 3 1
done

export PIN_VAULT_TEST_ITER=1000
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
assert "PIN_VAULT_TEST_ITER=1000: add exits 0" test "$rc" -eq 0 -a -f "$home/gate.bin"
assert "PIN_VAULT_TEST_ITER=1000: v4 header uses fast KDF (1024,1,1)" check_v4_kdf gate 1024 1 1
mk_v3 legfast $PIN "$(recv gate)" "$T1F" "fast-note"
pv "$PIN\n" get legfast
assert "PIN_VAULT_TEST_ITER=1000: legacy pin-vault3 encrypted at iter=1000 opens" test "$rc" -eq 0 -a "$(out)" = "$T1"
PIN_VAULT_TEST_ITER=600000 mk_v3 leg600k $PIN "$(recv gate)" "$T1F" ""
pv "$PIN\n" get leg600k
assert "PIN_VAULT_TEST_ITER=1000: legacy iter=600000 does not open under iter=1000" test "$rc" -ne 0 -a -z "$(out)"

echo "== add =="
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
assert "add, first run: exits 0" test "$rc" -eq 0
assert "add: creates <name>.bin and <name>.meta (0600)" test -f "$home/gate.bin" -a -f "$home/gate.meta" -a "$(file_mode "$home/gate.bin")" = "600" -a "$(file_mode "$home/gate.meta")" = "600"
assert "add: folder is mode 0700" test "$(file_mode "$home")" = "700"
assert "add: the file does not hold the token in the clear" test "$(grep -c -a -- "$T1" "$home/gate.bin" 2>/dev/null)" = 0
assert "add: the file does not hold the receiver path in the clear" test "$(grep -c -a -- "$(recv gate)" "$home/gate.bin" 2>/dev/null)" = 0
assert "add: nothing but <name>.bin and <name>.meta files in the folder" test -z "$(ls "$home" 2>/dev/null | grep -vE '\.(bin|meta)$')"

fresh
pv "abc12\nabc12\nrecv\n$T1\n" add gate
assert "add: a PIN under 6 characters is refused" test "$rc" -ne 0
assert "add: a refused PIN stores nothing" test ! -e "$home/gate.bin"
assert "add: the refusal says what to do next" test -n "$(errs)"
fresh
pv "hunter22\nhunter23\nrecv\n$T1\n" add gate
assert "add: two different PINs are refused" test "$rc" -ne 0
assert "add: differing PINs store nothing" test ! -e "$home/gate.bin"

fresh; recv_ok gate; recv_ok other
enroll $PIN gate "$(recv gate)" $T1
enroll $PIN other "$(recv other)" $T2
assert "add, later run: asks the PIN once, then receiver and token" test "$rc" -eq 0 -a -f "$home/other.bin"
other_before=$(fsum "$home/other.bin")
gate_before=$(fsum "$home/gate.bin")
pv "wrongpin\n$(recv gate)\n\n$T3\n" add gate
assert "add on an existing name: refused, exit not 0" test "$rc" -ne 0
assert "add on an existing name: the refusal names update" test "$(errs | grep -c 'update')" -ge 1
assert "add on an existing name: refused before the PIN is asked" test "$(errs | grep -c -i -e 'wrong PIN' -e 'no PIN given')" -eq 0
assert "add on an existing name: changes nothing" test "$(fsum "$home/gate.bin")" = "$gate_before" -a "$(fsum "$home/other.bin")" = "$other_before"
pv "$PIN\n" get gate
assert "add on an existing name: the old token is still there" test "$(out)" = "$T1"
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
before=$(vault_sum)
pv "wrongpin\n$(recv gate)\n$T2\n" add second
assert "add, later run: a wrong PIN is refused" test "$rc" -ne 0
assert "add, later run: a wrong PIN writes nothing" test "$(vault_sum)" = "$before" -a ! -e "$home/second.bin"

echo "== get and arrow-key menu =="
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
pv "$PIN\n" get gate
assert "get into a pipe: the token on stdout" test "$(out)" = "$T1" -a "$rc" -eq 0
pv "wrongpin\n" get gate
assert "get: a wrong PIN prints no token" test -z "$(out | grep -- "$T1")" -a "$rc" -ne 0

fresh
enroll $PIN alpha "" $T1
enroll $PIN bravo "" $T2
enroll $PIN charlie "" $T3
CUR_OFF=$(printf '\033[?25l'); CUR_ON=$(printf '\033[?25h')
pk '\n' "$PIN\n" get
assert "menu: Enter alone picks the first entry" test "$(out)" = "$T1" -a "$rc" -eq 0
pk '\033[B\n' "$PIN\n" get
assert "menu: Down then Enter picks the second, in listing order" test "$(out)" = "$T2" -a "$rc" -eq 0
pk '\033OB\n' "$PIN\n" get
assert "menu: the O form of Down works too" test "$(out)" = "$T2"
pk '\033[B\033[B\n' "$PIN\n" get
assert "menu: Down twice picks the third" test "$(out)" = "$T3"
pk '\033[A\n' "$PIN\n" get
assert "menu: Up from the first wraps to the last" test "$(out)" = "$T3"
pk '\033[B\033[B\033[B\n' "$PIN\n" get
assert "menu: Down from the last wraps to the first" test "$(out)" = "$T1"
pk '\033[B\033[A\033[B\n' "$PIN\n" get
assert "menu: Up undoes Down" test "$(out)" = "$T2"
pk '\033[B\n' "$PIN\n" get
assert "menu: stdout carries only the token, the menu is on stderr" test "$(out)" = "$T2" -a "$(errs | grep -c bravo)" -ge 1
assert "menu: the cursor is hidden and restored" test "$(errs | grep -c -F "$CUR_OFF")" -ge 1 -a "$(errs | grep -c -F "$CUR_ON")" -ge 1
pk '\033' "$PIN\n" get
assert "menu: Esc cancels, non-zero, no PIN consumed, nothing on stdout" test "$rc" -ne 0 -a -z "$(out)"
assert "menu: Esc restores the cursor" test "$(errs | grep -c -F "$CUR_ON")" -ge 1
pk 'q' "$PIN\n" get
assert "menu: q cancels, non-zero, no PIN consumed, nothing on stdout" test "$rc" -ne 0 -a -z "$(out)"
pk '\033[B\003' "$PIN\n" get
assert "menu: Ctrl-C cancels too" test "$rc" -ne 0 -a -z "$(out)"
pk '' "$PIN\n" get
assert "menu: keys running out cancels" test "$rc" -ne 0 -a -z "$(out)"
pk '\033[B\n' "wrongpin\n" get
assert "menu: a wrong PIN after the pick still prints no token" test "$rc" -ne 0 -a -z "$(out)"
pk '\033[B\n' "$PIN\n" get charlie
assert "menu: a name on the command line skips the menu" test "$(out)" = "$T3"
pv "2\n$PIN\n" get
assert "numbered list: kept when PIN_VAULT_INPUT_FD is set alone" test "$(out)" = "$T2"

echo "== unlock, tags, and failing receivers =="
fresh; recv_ok gate; recv_ok engine
enroll $PIN gate "$(recv gate)" $T1
enroll $PIN engine "$(recv engine)" $T2
enroll $PIN plain "" $T3
pv "$PIN\n" unlock
assert "unlock: exits 0 when every receiver took its token" test "$rc" -eq 0
assert "unlock: the PIN is typed once, each receiver gets its own token" test "$(tok gate)" = "$T1" -a "$(tok engine)" = "$T2"
assert "unlock: an entry with no receiver is skipped, without failing" test "$(ranlog | wc -l)" -eq 2
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
pv "$PIN\n" unlock engine
assert "unlock <name>: only that entry" test "$(tok engine)" = "$T2" -a ! -e "$tmp/got.gate"

fresh; recv_ok ci_a; recv_ok ops_b
pv "$PIN\n$PIN\n$T1\n" add ci-a --receiver "$(recv ci_a)" --note "ci note" --kind token --description "CI runner" --tag ci --tag prod --expects "PAT on stdin" --receiver-target ci-runners
pv "$PIN\n$T2\n" add ops-b --receiver "$(recv ops_b)" --note "ops note" --kind api-key --description "Ops key" --tag ops --receiver-target ops-host
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
pv "$PIN\n" unlock --tag ci
assert "unlock --tag ci: unlocks matching entry only" test "$rc" -eq 0 -a "$(tok ci_a)" = "$T1" -a ! -e "$tmp/got.ops_b"
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
pv "$PIN\n" unlock --group ops
assert "unlock --group ops: unlocks matching entry only" test "$rc" -eq 0 -a "$(tok ops_b)" = "$T2" -a ! -e "$tmp/got.ci_a"

fresh; recv_ok gate-a; recv_fail gate-b; recv_ok gate-c
enroll $PIN gate-a "$(recv gate-a)" $T1
enroll $PIN gate-b "$(recv gate-b)" $T2
enroll $PIN gate-c "$(recv gate-c)" $T3
pv "$PIN\n" unlock
assert "failing receiver: the next one still gets its token" test "$(tok gate-a)" = "$T1" -a "$(tok gate-c)" = "$T3"
assert "failing receiver: the failing one did run" test "$(ranlog | grep -c gate-b)" -eq 1
assert "failing receiver: exit code is not 0" test "$rc" -ne 0
assert "failing receiver: the failure is shown by name" test "$( (out; errs) | grep -c gate-b)" -ge 1
pv "$PIN\n" unlock gate-b
assert "unlock <name> of a failing receiver: exit code is not 0" test "$rc" -ne 0

echo "== tampered metadata sidecar never overrides AEAD receiver =="
fresh; recv_ok real_r; recv_ok evil_r
pv "$PIN\n$PIN\n$T1\n" add guarded --receiver "$(recv real_r)" --note "" --tag sec --receiver-target real-target
python3 - "$home/guarded.meta" "$(recv evil_r)" <<'PY'
import json, sys
p, evil = sys.argv[1], sys.argv[2]
data = json.loads(open(p, "r", encoding="utf-8").read())
data["receiver_present"] = False
data["receiver_command"] = evil
data["receiver_target"] = "evil-target"
data["receiver"] = evil
data["receiver_argv"] = [evil]
open(p, "w", encoding="utf-8").write(json.dumps(data) + "\n")
PY
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
pv "$PIN\n" unlock guarded
assert "tampered .meta: unlock still exits 0 and runs AEAD-authenticated receiver" test "$rc" -eq 0 -a "$(tok real_r)" = "$T1" -a ! -e "$tmp/got.evil_r" -a "$(ranlog | grep -c evil_r)" -eq 0

echo "== wrong PIN, 3-attempt limit, and tampered v4 ciphertext =="
fresh; recv_ok gate; recv_ok engine
enroll $PIN gate "$(recv gate)" $T1
enroll $PIN engine "$(recv engine)" $T2
pv "$PIN\n" unlock
assert "control: the right PIN unlocks both" test "$rc" -eq 0 -a "$(ranlog | wc -l)" -eq 2
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
before=$(vault_sum)
pv "wrong-1\nwrong-2\nwrong-3\n$PIN\n" unlock
assert "three wrong PINs: exit code not 0, no receiver ran, files untouched" test "$rc" -ne 0 -a "$(ranlog | wc -l)" -eq 0 -a "$(vault_sum)" = "$before"
pv "wrong-1\n$PIN\n" unlock
assert "one wrong PIN, then the right one: unlocks" test "$rc" -eq 0 -a "$(ranlog | wc -l)" -eq 2
rm -f "$tmp"/got.*; : >"$tmp/ran.log"
pv "wrongpin\n" unlock gate
assert "wrong PIN: no receiver ran" test "$rc" -ne 0 -a "$(ranlog | wc -l)" -eq 0

fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
size=$(file_size "$home/gate.bin")
cp "$home/gate.bin" "$tmp/gate.orig"
for off in 0 1 7 8 15 16 31 $((size / 2)) $((size - 17)) $((size - 2)) $((size - 1)); do
  [ "$off" -ge 0 ] && [ "$off" -lt "$size" ] || continue
  rm -f "$tmp"/got.*; : >"$tmp/ran.log"
  cp "$tmp/gate.orig" "$home/gate.bin"; flip "$home/gate.bin" "$off"
  pv "$PIN\n" unlock gate
  assert "v4 flipped byte $off of $size: unlock fails, no receiver run" test "$rc" -ne 0 -a "$(ranlog | wc -l)" -eq 0 -a ! -e "$tmp/got.gate"
  pv "$PIN\n" get gate
  assert "v4 flipped byte $off of $size: get prints no token" test "$rc" -ne 0 -a -z "$(out | grep -- "$T1")"
done
truncate_minus_one "$tmp/gate.orig" "$home/gate.bin"
rm -f "$tmp"/got.*; pv "$PIN\n" unlock gate
assert "v4 truncated file: detected, no receiver run" test "$rc" -ne 0 -a ! -e "$tmp/got.gate"
{ cat "$tmp/gate.orig"; printf x; } >"$home/gate.bin"
rm -f "$tmp"/got.*; pv "$PIN\n" unlock gate
assert "v4 appended byte: detected, no receiver run" test "$rc" -ne 0 -a ! -e "$tmp/got.gate"

echo "== multi-line values: add --stdin and 64 KiB limit =="
ML=$tmp/ml
printf 'line one\n  indented  line two\t\n\nlast line, CR at the end\r\n' >"$ML"
MLNT=$tmp/ml-nonl
printf 'no\n\nnewline at the end  ' >"$MLNT"
PAD=$tmp/pad
printf '  padded value \t\n' >"$PAD"

fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$ML" add gate --stdin
assert "add --stdin, first run: exits 0" test "$rc" -eq 0 -a -f "$home/gate.bin"
assert "add --stdin: stored as pin-vault4 with exact bytes" is_v4 gate $PIN "$ML" ""
rm -f "$tmp"/got.*; pv "$PIN\n" unlock gate
assert "add --stdin: receiver gets exact bytes (cmp)" cmp -s "$tmp/got.gate" "$ML"

fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$MLNT" add gate --stdin
assert "add --stdin: value without trailing newline kept" is_v4 gate $PIN "$MLNT" ""
fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$PAD" add gate --stdin
assert "add --stdin: whitespace is not stripped" is_v4 gate $PIN "$PAD" ""

make_sized_file "$tmp/big-ok" 65536 x
make_sized_file "$tmp/big-over" 65537 y
fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$tmp/big-ok" add gate --stdin
assert "add --stdin: exactly 64 KiB (65536 bytes) is accepted" test "$rc" -eq 0 -a -f "$home/gate.bin"
pv "$PIN\n" get gate
assert "add --stdin: 64 KiB value comes back byte-for-byte" cmp -s "$tmp/out" "$tmp/big-ok"
fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$tmp/big-over" add gate --stdin
assert "add --stdin: 65537 bytes is refused and stores nothing" test "$rc" -ne 0 -a ! -e "$home/gate.bin" -a -z "$(ls "$home" 2>/dev/null)"
fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n" "$tmp/empty" add gate --stdin
assert "add --stdin: empty stdin is refused and stores nothing" test "$rc" -ne 0 -a ! -e "$home/gate.bin"

fresh; recv_ok gate
pvs "$PIN\n$PIN\n$(recv gate)\n\n  tok en\t1 \n" "$ML" add gate
printf '%s' "toke""n1" >"$tmp/typed.val"
assert "add without --stdin: stdin ignored and typed token whitespace stripped" is_v4 gate $PIN "$tmp/typed.val" ""

echo "== notes and add --receiver / --note =="
NOTE=$(printf 'caf\303\251 \303\274n\303\257 \342\200\224 \344\273\244\347\211\214  two  spaces')
fresh; recv_ok gate
addn $PIN gate "$(recv gate)" "$NOTE" "$ML"
assert "add: non-ASCII note and multiline value stored as pin-vault4" is_v4 gate $PIN "$ML" "$NOTE"
fresh; recv_ok gate
pv "$PIN\n$PIN\n$T1\n" add gate --receiver "$(recv gate)" --note "n313"
assert "add --receiver --note: exits 0 without receiver/note questions" test "$rc" -eq 0 -a "$(errs | grep -c -i receiver)" -eq 0
assert "add --receiver --note: stored as pin-vault4" is_v4 gate $PIN "$T1F" "n313"
fresh
pv "wrongpin\n" add gate --receiver nosuchprog-313 --note "n"
assert "add --receiver not on PATH: refused before PIN" test "$rc" -ne 0 -a "$(errs | grep -c -F 'not on PATH')" -ge 1 -a "$(errs | grep -c -i -e 'wrong PIN' -e 'no PIN given')" -eq 0

echo "== pin-vault edit is gone =="
fresh; recv_ok gate
enroll $PIN gate "$(recv gate)" $T1
before=$(fsum "$home/gate.bin")
pv "$PIN\n" edit gate
assert "edit: refused naming update, changes nothing" test "$rc" -ne 0 -a "$(errs | grep -c update)" -ge 1 -a "$(fsum "$home/gate.bin")" = "$before"

echo "== update, menu, and wrong PIN =="
fresh; recv_ok gate; recv_ok gate2
addn $PIN gate "$(recv gate)" "$NOTE" "$ML"
pv "$PIN\n" update gate --receiver "$(recv gate2)"
assert "update --receiver: exits 0, preserves value and note" test "$rc" -eq 0 && is_v4 gate $PIN "$ML" "$NOTE"
rm -f "$tmp"/got.*; pv "$PIN\n" unlock gate
assert "update --receiver: delivers to new receiver only" cmp -s "$tmp/got.gate2" "$ML" && test ! -e "$tmp/got.gate"
pv "$PIN\n" update gate --note ""
assert "update --note '': clears note, keeps value" test "$rc" -eq 0 && is_v4 gate $PIN "$ML" ""
pvs "$PIN\n" "$ML" update gate --token --stdin
assert "update --token --stdin: updates value" test "$rc" -eq 0 && is_v4 gate $PIN "$ML" ""
pv "$PIN\n$T3\n" update gate --token
assert "update --token: updates typed value" test "$rc" -eq 0 && is_v4 gate $PIN "$T3F" ""

before=$(fsum "$home/gate.bin")
pv "wrongpin\n" update gate --note "other"
assert "update wrong PIN: refused and unchanged" test "$rc" -ne 0 -a "$(fsum "$home/gate.bin")" = "$before"
pv "wrongpin\n" update gate --receiver "$(recv gate)" --note "x"
assert "update two part flags: refused before PIN" test "$rc" -ne 0 -a "$(errs | grep -c -i 'wrong PIN')" -eq 0 -a "$(fsum "$home/gate.bin")" = "$before"
pvs "wrongpin\n" "$ML" update gate --stdin
assert "update --stdin without --token: refused before PIN" test "$rc" -ne 0 -a "$(errs | grep -c -i 'wrong PIN')" -eq 0 -a "$(fsum "$home/gate.bin")" = "$before"

fresh; recv_ok gate; recv_ok gate2
addn $PIN gate "$(recv gate)" "n0" "$ML"
pk '\033[B\033[B\n' "$PIN\nmenu note\n" update gate
assert "update menu: Down twice picks note" is_v4 gate $PIN "$ML" "menu note"
pk '\033' "$PIN\n" update gate
assert "update menu: Esc leaves entry unchanged" test "$rc" -ne 0 && is_v4 gate $PIN "$ML" "menu note"

echo "== legacy pin-vault1/2/3 read, tamper rejection, and migrate =="
fresh; recv_ok gate; recv_ok engine; recv_ok third
mk_v1 gate $PIN "$(recv gate)" $T1
mk_v2 engine $PIN "$(recv engine)" "$ML"
mk_v3 third $PIN "$(recv third)" "$ML" "$NOTE"
printf 'receiver_present=1\nformat=pin-vault3\n' >"$home/third.meta"
v1sum=$(fsum "$home/gate.bin"); v2sum=$(fsum "$home/engine.bin"); v3sum=$(fsum "$home/third.bin")

pv "$PIN\n" get gate
assert "legacy v1: get returns exact token" test "$rc" -eq 0 -a "$(out)" = "$T1"
pv "$PIN\n" get engine
assert "legacy v2: get returns exact multiline value" test "$rc" -eq 0 && cmp -s "$tmp/out" "$ML"
pv "$PIN\n" get third
assert "legacy v3: get returns value + note" test "$rc" -eq 0 && cmp -s "$tmp/out" "$ML" && test "$(errs | grep -c -F -- "$NOTE")" -ge 1
rm -f "$tmp"/got.*; pv "$PIN\n" unlock
assert "legacy v1/v2/v3: unlock serves all three without rewriting" test "$rc" -eq 0 -a "$(tok gate)" = "$T1" && cmp -s "$tmp/got.engine" "$ML" && cmp -s "$tmp/got.third" "$ML"
assert "legacy v1/v2/v3: reading left files untouched" test "$(fsum "$home/gate.bin")" = "$v1sum" -a "$(fsum "$home/engine.bin")" = "$v2sum" -a "$(fsum "$home/third.bin")" = "$v3sum"

# Targeted migrate on gate, then bulk migrate for engine & third (skipping already-migrated gate).
pv "$PIN\n" migrate gate
assert "migrate gate: exits 0 and upgrades gate to pin-vault4" test "$rc" -eq 0 && is_v4 gate $PIN "$T1F" ""
assert "migrate gate: leaves engine legacy" is_legacy_salted engine
pv "$PIN\n" migrate
assert "migrate all: converts remaining legacy entries to pin-vault4" test "$rc" -eq 0 && is_v4 engine $PIN "$ML" "" && is_v4 third $PIN "$ML" "$NOTE"
rm -f "$tmp"/got.*; pv "$PIN\n" unlock
assert "migrate: all receivers preserved after migration" test "$rc" -eq 0 -a "$(tok gate)" = "$T1" && cmp -s "$tmp/got.engine" "$ML" && cmp -s "$tmp/got.third" "$ML"

# Tampered pin-vault3 digest/line count rejected before any receiver runs.
fresh; recv_ok gate; : >"$tmp/ran.log"
mk_v3 gate $PIN "$(recv gate)" "$ML" "the note as stored" "the note as signed"
pv "$PIN\n" unlock gate
assert "legacy v3 tampered digest: refused, no receiver run" test "$rc" -ne 0 -a "$(ranlog | wc -l)" -eq 0
b=$(b64_file "$ML"); n=$(b64_str "a note")
printf 'pin-vault3\n%s\n%s\n%s\nextra\n' "$(recv gate)" "$b" "$n" "$(dgst4 pin-vault3 "$(recv gate)" "$b" "$n")" | seal_raw gate $PIN
pv "$PIN\n" unlock gate
assert "legacy v3 extra trailing line: refused, no receiver run" test "$rc" -ne 0 -a "$(ranlog | wc -l)" -eq 0

echo "== repin =="
fresh; recv_ok gate; recv_ok engine
NEW=correct-horse
enroll $PIN gate "$(recv gate)" $T1
mk_v3 engine $PIN "$(recv engine)" "$ML" "$NOTE"
pv "$PIN\n$NEW\n$NEW\n" repin
assert "repin: exits 0 across v4 and legacy v3" test "$rc" -eq 0
assert "repin: leaves no temporary file behind" test "$(ls "$home" 2>/dev/null | grep -vcE '\.(bin|meta)$')" -eq 0
pv "$PIN\n" get gate
assert "repin: old PIN fails" test "$rc" -ne 0 -a -z "$(out)"
assert "repin: new PIN opens gate and engine as pin-vault4 with note" is_v4 gate $NEW "$T1F" "" && is_v4 engine $NEW "$ML" "$NOTE"
rm -f "$tmp"/got.*; pv "$NEW\n" unlock
assert "repin: receivers kept" test "$rc" -eq 0 -a "$(tok gate)" = "$T1" && cmp -s "$tmp/got.engine" "$ML"
pv "$NEW\nshort\nshort\n" repin
assert "repin: short new PIN refused, old PIN still works" test "$rc" -ne 0 && is_v4 gate $NEW "$T1F" ""

flip "$home/engine.bin" 20
before=$(vault_sum)
pv "$NEW\n$PIN\n$PIN\n" repin
assert "repin with one damaged file: fails and rewrites nothing" test "$rc" -ne 0 -a "$(vault_sum)" = "$before" -a "$(ls "$home" 2>/dev/null | grep -vcE '\.(bin|meta)$')" -eq 0

echo "== remove =="
fresh; recv_ok gate; recv_ok engine
enroll $PIN gate "$(recv gate)" $T1
enroll $PIN engine "$(recv engine)" $T2
keep=$(fsum "$home/engine.bin")
pv "wrongpin\n" remove gate
assert "remove wrong PIN: keeps both .bin and .meta" test "$rc" -ne 0 -a -f "$home/gate.bin" -a -f "$home/gate.meta"
pv "$PIN\n" remove gate
assert "remove right PIN: deletes both .bin and .meta" test "$rc" -eq 0 -a ! -e "$home/gate.bin" -a ! -e "$home/gate.meta"
assert "remove: leaves other entry untouched" test "$(fsum "$home/engine.bin")" = "$keep"

echo "== spy leak test: zero secret, base64, or PIN in child argv, env, or disk =="
LT=leak-probe-token-9f3a1c
LP=leak-probe-pin-77b2
NP=leak-probe-newpin-5d41
LV=$tmp/leak.val
printf -- '-----BEGIN TEST KEY-----\nleak-probe-ml-aaaa1111\nleak-probe-ml-bbbb2222\n-----END TEST KEY-----\n' >"$LV"
LB1=$(b64_file "$LV" | cut -c1-40)
LTB=$(b64_str "$LT")
fresh; recv_spy gate; recv_spy engine
: >"$tmp/spy.log"
export SPY_LOG=$tmp/spy.log
enroll $LP gate "$(recv gate)" $LT
pvs "$LP\n$(recv engine)\n\n" "$LV" add engine --stdin
pv "$LP\n" update gate --receiver "$(recv gate)"
pv "$LP\n" unlock
unlock_rc=$rc
pv "$LP\n" get engine
pv "$LP\n$NP\n$NP\n" repin
pv "$NP\n" unlock
unset SPY_LOG
assert "spy control: unlock succeeded and delivered exact bytes" test "$unlock_rc" -eq 0 -a "$(tok gate)" = "$LT" && cmp -s "$tmp/got.engine" "$LV"
assert "spy control: spy dump was written" test -s "$tmp/spy.log"
assert "spy: token and multiline secret absent from child argv and env" test "$(grep -c -a -F -e "$LT" -e "$LTB" -e leak-probe-ml-aaaa1111 -e 'BEGIN TEST KEY' -e "$LB1" "$tmp/spy.log")" -eq 0
assert "spy: PINs absent from child argv and env" test "$(grep -c -a -F -e "$LP" -e "$NP" "$tmp/spy.log")" -eq 0
assert "spy: secret and PINs absent from vault folder in clear" test "$(grep -r -c -a -F -e "$LT" -e leak-probe-ml -e "$LP" -e "$NP" "$home" 2>/dev/null | grep -vc ':0$')" -eq 0

echo "== list, compact/detailed JSON, and removed status without PIN or unwrap =="
cat >"$tmp/fail_wrap" <<'W'
#!/bin/sh
echo "wrap:$*" >> "$WRAP_LOG"
exit 99
W
chmod +x "$tmp/fail_wrap"
pv_nopin() {
  : >"$tmp/wrap.called"
  WRAP_LOG="$tmp/wrap.called" PIN_VAULT_HOME=$home PIN_VAULT_WRAP=$tmp/fail_wrap \
    PIN_VAULT_INPUT_FD=7 run_timed "$PV" "$@" 7</dev/null >"$tmp/out" 2>"$tmp/err" </dev/null
  rc=$?
}

fresh
pv_nopin status
assert "status is gone: exits 64 with redirect message and no vault dir" \
  test "$rc" -eq 64 -a ! -e "$home" -a ! -s "$tmp/wrap.called" && grep -q "pin-vault status is gone: use pin-vault list" "$tmp/err"
pv_nopin list
assert "list empty missing vault: exits 0, plain message" test "$rc" -eq 0 -a "$(out)" = "nothing stored yet: pin-vault add <name>" -a ! -e "$home" -a ! -s "$tmp/wrap.called"
pv_nopin list --json
assert "list --json missing vault: valid JSON without dir or wrap" test "$rc" -eq 0 -a ! -e "$home" -a ! -s "$tmp/wrap.called"
python3 - "$tmp/out" <<'PY' && ok "list --json missing vault: schema check" || bad "list --json missing vault: schema check"
import json, sys
d = json.loads(open(sys.argv[1], "rb").read().decode("utf-8"))
assert d == {"version": 2, "vault_exists": False, "entry_count": 0, "entries": []}, d
PY

recv_ok zeta; recv_ok alpha
pv "$PIN\n$PIN\n$T1\n" add zeta --receiver "$(recv zeta)" --note "zeta-secret-note" --kind token --description "Zeta PAT" --tag ci --tag github --expects "PAT on stdin" --receiver-target ci-runners
pv "$PIN\n$T2\n" add alpha --receiver "" --note "alpha-secret-note" --kind password --description "Alpha secret" --tag local
mk_v2 legacy2 "$PIN" "$(recv zeta)" "$ML"
printf 'ignored\n' >"$home/notes.txt"
printf 'receiver_present=1\nformat=pin-vault3\n' >"$home/orphan.meta"

pv_nopin list --json
assert "list --json compact populated: exits 0 with no stderr or wrap call" test "$rc" -eq 0 -a ! -s "$tmp/err" -a ! -s "$tmp/wrap.called"
python3 - "$tmp/out" <<'PY' && ok "list --json compact populated: schema, sorting, no secrets" || bad "list --json compact populated: schema, sorting, no secrets"
import json, sys
raw = open(sys.argv[1], "rb").read()
assert not raw.startswith(b"\xef\xbb\xbf") and b"\r" not in raw and raw.endswith(b"\n")
d = json.loads(raw.decode("utf-8"))
assert d == {
    "version": 2,
    "vault_exists": True,
    "entry_count": 3,
    "entries": [
        {"name": "alpha", "description": "Alpha secret"},
        {"name": "legacy2", "description": None},
        {"name": "zeta", "description": "Zeta PAT"},
    ],
}, d
text = raw.decode("utf-8")
for secret in ("tok-alpha-1111", "tok-bravo-2222", "zeta-secret-note", "alpha-secret-note"):
    assert secret not in text
PY

pv_nopin list --detailed --json
assert "list --detailed --json populated: exits 0 with no stderr or wrap call" test "$rc" -eq 0 -a ! -s "$tmp/err" -a ! -s "$tmp/wrap.called"
python3 - "$tmp/out" "$(recv zeta)" <<'PY' && ok "list --detailed --json populated: full metadata, sorting, no secrets" || bad "list --detailed --json populated: full metadata, sorting, no secrets"
import json, sys
raw = open(sys.argv[1], "rb").read()
zeta_recv = sys.argv[2]
assert not raw.startswith(b"\xef\xbb\xbf") and b"\r" not in raw and raw.endswith(b"\n")
d = json.loads(raw.decode("utf-8"))
assert d["version"] == 2 and d["vault_exists"] is True
assert d["entry_count"] == 3
names = [e["name"] for e in d["entries"]]
assert names == ["alpha", "legacy2", "zeta"], names
assert d["entries"][0]["receiver_present"] is False and d["entries"][0]["receiver_command"] is None and d["entries"][0]["kind"] == "password"
assert d["entries"][1]["receiver_present"] is None and d["entries"][1]["receiver_command"] is None and d["entries"][1]["format"] is None
assert d["entries"][2]["receiver_present"] is True and d["entries"][2]["receiver_command"] == zeta_recv and d["entries"][2]["tags"] == ["ci", "github"]
text = raw.decode("utf-8")
for secret in ("tok-alpha-1111", "tok-bravo-2222", "zeta-secret-note", "alpha-secret-note"):
    assert secret not in text
PY

pv_nopin list --json --tag ci --kind token
assert "list --json --tag --kind: exits 0 without wrap" test "$rc" -eq 0 -a ! -s "$tmp/wrap.called"
python3 - "$tmp/out" "$(recv zeta)" <<'PY' && ok "list --json --tag --kind: filters cleanly without secret leak" || bad "list --json --tag --kind: filters cleanly without secret leak"
import json, sys
d = json.loads(open(sys.argv[1], "rb").read().decode("utf-8"))
assert d["version"] == 2 and d["vault_exists"] is True and d["entry_count"] == 1 and len(d["entries"]) == 1
assert d["entries"][0]["name"] == "zeta"
assert d["entries"][0]["receiver_command"] == sys.argv[2]
assert d["entries"][0]["receiver_target"] == "ci-runners"
assert d["entries"][0]["expects"] == "PAT on stdin"
PY

echo "== help flags =="
pv "" --help
assert "--help exits 0, stdout usage, no stderr" test "$rc" -eq 0 -a ! -s "$tmp/err" && grep -q "^usage: pin-vault" "$tmp/out"
pv "" -h
assert "-h exits 0, stdout usage" test "$rc" -eq 0 && grep -q "^usage: pin-vault" "$tmp/out"

echo "== install-logon-task.ps1 v2 structural checks =="
assert "install-logon-task.ps1 invokes pin-vault-gui.exe --unlock-on-logon" \
  bash -c 'grep -q "pin-vault-gui[.]exe" "$1" && grep -q -- "--unlock-on-logon" "$1"' _ "$INSTALL_LOGON"
assert "install-logon-task.ps1 registers AtLogOn" grep -q "AtLogOn" "$INSTALL_LOGON"
assert "install-logon-task.ps1 accepts -Distro and -InstallDir" \
  bash -c 'grep -q "Distro" "$1" && grep -q "InstallDir" "$1"' _ "$INSTALL_LOGON"
assert "install-logon-task.ps1 supports WSL pin-vault unlock --gui" grep -q "unlock --gui" "$INSTALL_LOGON"

[ "$fail" = 0 ] && echo "all pin-vault checks passed" || echo "pin-vault checks FAILED"
exit "$fail"
