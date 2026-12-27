#!/bin/sh
# Drive the desktop app over a ledger made here: `scripts/app-smoke.sh [DIR [LANGUAGE]]` keeps its pictures in DIR.
set -eu
cd "$(dirname "$0")/.."
APP=$(scripts/build-app.sh --smoke)
RUN="$APP/Contents/MacOS/RavaSmoke"
T=$(mktemp -d)
trap 'defaults delete dev.adzuki.rava-smoke >/dev/null 2>&1 || true; rm -rf "$T"' EXIT
defaults delete dev.adzuki.rava-smoke >/dev/null 2>&1 || true
mkdir -p "$T/papers/Assets/Cash" "$T/in"
: > "$T/import.toml"
echo "D,A,N" > "$T/chosen.csv"
cat > "$T/main.beancount" <<'L'
option "title" "Smoke"
option "operating_currency" "EUR"
option "documents" "papers"
2026-01-01 custom "fava-option" "import-config" "import.toml"
2026-01-01 custom "fava-option" "import-dirs" "in"
2026-01-01 open Assets:Cash
2026-01-01 open Expenses:Food
2026-01-01 open Income:Pay
2026-01-01 open Assets:Owed
2026-01-01 custom "adzuki-report" "claims" Assets:Owed

2026-02-02 * "Railway" "to a client" #reimbursed ^reimburse-1
  document: "2026-02-03 rail.png"
  document-2: "2026-02-03 bank-2024-01.pdf"
  Assets:Owed  50.00 EUR
  Assets:Cash

2026-02-01 * "Employer" "pay"
  Assets:Cash  100.00 EUR
  Income:Pay

2026-02-03 * "Grocer" "bread"
  Expenses:Food  4.20 EUR
  Assets:Cash
L
printf 'option "title" "Other"\n2026-01-01 open Assets:Cash\n' > "$T/other.beancount"
cp crates/adzuki-import/tests/pdf/*.pdf "$T/papers/Assets/Cash/" 2>/dev/null || true
sips -s format png "crates/adzuki-import/tests/pdf/bank-2024-01.pdf" --out "$T/papers/Assets/Cash/2026-02-03 rail.png" >/dev/null
for f in "$T"/papers/Assets/Cash/*.pdf; do mv "$f" "$T/papers/Assets/Cash/2026-02-03 $(basename "$f")"; done
# a repository with a remote and a hook, and the environment that the Finder gives
export GIT_CONFIG_GLOBAL=/dev/null
git init -q --bare -b main "$T/there.git"
git -C "$T" init -q -b main
git -C "$T" config user.name Ann
git -C "$T" config user.email ann@example.com
git -C "$T" remote add origin "$T/there.git"
printf '#!/bin/sh\necho "$PATH" > "%s/hooked"\n' "$T" > "$T/.git/hooks/pre-commit"
chmod +x "$T/.git/hooks/pre-commit"
git -C "$T" add main.beancount other.beancount
git -C "$T" commit -qm First
git -C "$T" push -qu origin main
env -i HOME="$HOME" USER="$USER" TMPDIR="${TMPDIR:-/tmp}" PATH=/usr/bin:/bin:/usr/sbin:/sbin GIT_CONFIG_GLOBAL=/dev/null \
    "$RUN" first "$T" ${2:+-AppleLanguages "($2)"} | tee "$T/first.log"
grep -qx ok "$T/first.log"
"$RUN" again "$T" | tee "$T/again.log"
grep -qx ok "$T/again.log"
# killed, the app leaves no server behind
"$RUN" hold "$T" > "$T/pids" &
app=$!
for _ in $(seq 100); do [ -s "$T/pids" ] && break; sleep 0.1; done
pids=$(cat "$T/pids")
[ "$(echo "$pids" | wc -w)" -eq 2 ]
kill -9 "$app"
sleep 0.5
for p in $pids; do if kill -0 "$p" 2>/dev/null; then echo "server $p outlived the app"; exit 1; fi; done
echo "no server left"
if [ $# -gt 0 ]; then mkdir -p "$1" && cp "$T"/*.png "$1/"; fi
