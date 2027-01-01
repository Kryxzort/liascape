#!/usr/bin/env bash
# Hermetic timing test of Browse's card pictures: a Workshop card's still (/still, a frame made from its gif preview) and
# its gif (/anim, the preview trimmed of a fade from black), both made from a gif on Steam's image CDN. A temp HOME + XDG
# dirs, no network (`unshare -rnm` + `scripts/test-netns.sh`: loopback only, no nscd), a private backend, a fake CDN on loopback
# (scripts/test-fixtures/fake-image-cdn.mjs: ~1.1 MB gifs, 224×224, 56 frames, as Workshop previews are; one shared 8 MB/s
# link, 150 ms to the first byte) named cdn.test, and a slow DNS server for that name (scripts/test-fixtures/fake-dns.mjs,
# 500 ms an answer; the namespace's /etc/resolv.conf names only it). The page is
# scripts/test-fixtures/drive-card-pictures.mjs: 6 connections, each card's still first and its gif once that is in.
#  1. a page of 24 cards, cold: every still and gif arrives, each gif crosses the link ONCE (a card's still and gif share
#     one download), cdn.test is looked up once ("lookups"), and the page is done within 1.25× the time its 24 gifs take on
#     the link + 1.5 s.
#  2. the same page again: nothing fetched, nothing looked up, done within 1.5 s.
#  3. a page left while it loads (every request aborted at 600 ms, as a list switch drops its cards): the downloads nobody
#     waits for stop mid-way (none runs to the end after), and the next page is done within the same bound.
#  4. "still before trim": stills alone for 6 cold gifs that open on black (each one's trim re-encodes it): a still answers
#     as soon as its frame is made from the download, before the gif's trim is done (its trimmed file not there yet), and
#     the gifs asked after are each still that one download, trimmed.
#  5. "cut off": a gif's trim ended half-way, while it looks for the black start or while it re-encodes, by the backend's
#     stop or by the signal its own ffmpeg gets with it (a systemd unit's stop signals both at once): nothing is cached and
#     no temporary stays, and the next ask, after a new start, serves the trimmed gif. An ffmpeg that fails by itself still
#     leaves the untrimmed gif (better than none).
#  6. "hiccup": a gif whose first download breaks half-way, or gets a 503, is asked for once more and its card has its still
#     and gif; a 404 isn't, and a CDN that keeps failing is asked twice, not for ever.
#  7. "not a picture": an error page answered with 200 is never kept, the next ask gets the picture; a PNG, JPEG, WebP and
#     AVIF preview is taken as a gif is.
#  8. "a full disk": a still or a trimmed gif the disk had no room for isn't kept: once there is room the next ask has it whole.
# Never touches ~/.config/liascape, ~/.cache or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-card-pictures.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   CARD_PICTURES_OLD=1: the page asks as Card.tsx did before (every gif at once, then the stills): numbers only.
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), node, unshare + ip (iproute2), ffmpeg, curl, jq. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_CARDPIX_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in node unshare ip ffmpeg curl jq timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-cardpix)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-cardpix- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_CARDPIX_T=$T
  # the namespace's resolver names only 127.0.0.1, where the fake DNS server listens, asked by glibc itself
  timeout -k 10 300 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_CARDPIX_T
DLL=$T/backend/liascape-backend.dll
BP="" FP="" DP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
trap 'stopbe; [ -n "$FP" ] && kill $FP 2>/dev/null; [ -n "$DP" ] && kill $DP 2>/dev/null; pkill -P $$ 2>/dev/null' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
# the fake CDN listens on loopback: the media fetches may reach it (ApiSecurity.MediaLoopbackForTests)
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player LIASCAPE_TEST_MEDIA_LOOPBACK=1
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }

# a Workshop preview's size: ~1.1 MB, 224×224, 56 frames; "lead" opens on 0.3 s of black (its gif is trimmed and
# re-encoded), "plain" doesn't (served as it came)
mkdir -p "$T/cdn"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=black:size=224x224:rate=20:d=0.3" \
    -f lavfi -i "testsrc2=size=224x224:rate=20:d=2.5,noise=alls=25:allf=t+u" -filter_complex "[0][1]concat=n=2:v=1" "$T/cdn/lead.gif" \
  && ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=224x224:rate=20:d=2.8,noise=alls=25:allf=t+u" "$T/cdn/plain.gif" \
  || { echo "ABORT: ffmpeg can't make the fixtures"; exit 2; }
BPS=8000000
node "$ROOT/scripts/test-fixtures/fake-image-cdn.mjs" "$T/cdn.port" "$T/cdn" $BPS 150 > "$T/cdn.log" 2>&1 & FP=$!
for _ in $(seq 1 50); do [ -s "$T/cdn.port" ] && break; sleep 0.1; done
[ -s "$T/cdn.port" ] || { echo "ABORT: the fake CDN didn't start"; cat "$T/cdn.log"; exit 2; }
node "$ROOT/scripts/test-fixtures/fake-dns.mjs" 500 > "$T/dns.log" 2>&1 & DP=$!
for _ in $(seq 1 50); do grep -q ready "$T/dns.log" 2>/dev/null && break; sleep 0.1; done
grep -q ready "$T/dns.log" || { echo "ABORT: the fake DNS server didn't start"; cat "$T/dns.log"; exit 2; }
CDN=http://cdn.test:$(cat "$T/cdn.port") CDNIP=http://127.0.0.1:$(cat "$T/cdn.port")
GIFB=$(( ($(stat -c %s "$T/cdn/lead.gif") + $(stat -c %s "$T/cdn/plain.gif")) / 2 ))
N=24
# the bound: 1.25× the page's 24 gifs on the link, + 1.5 s (one lookup and the rest)
BOUND=$(( N * GIFB * 1250 / BPS + 1500 ))

LOG=$T/backend.log
startbe() {
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
  TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "http://127.0.0.1:$PORT/health" >/dev/null && break; sleep 0.1; done
  MEDIA=http://127.0.0.1:$((PORT + 1))
}
startbe
OLD=""; [ "${CARD_PICTURES_OLD:-}" = 1 ] && OLD=--old
page() { node "$ROOT/scripts/test-fixtures/drive-card-pictures.mjs" "$MEDIA" "$TOKEN" "$CDN" "$@" $OLD; }
stats() { curl -sf -m 5 "$CDNIP/stats"; }
lookups() { jq -s '[.[] | select(.name == "cdn.test" and .type == 1)] | length' "$T/dns.log"; }
ms() { jq -r .ms <<< "$1"; }

echo "== 1. a page of $N cards, cold (gifs of $GIFB bytes on a $BPS B/s link: bound $BOUND ms)"
R=$(page 0 $N); echo "   $R"
L1=$(lookups)
[ "$L1" -le 1 ] && ok "lookups: cdn.test looked up $L1 time(s) for the page's $((2 * N)) pictures" \
  || bad "lookups: cdn.test looked up $L1 times for the page's $((2 * N)) pictures (want 1): each one waits on the resolver"
S=$(stats)
[ "$(jq -r '.stills, .anims' <<< "$R" | paste -sd/)" = "$N/$N" ] && ok "every still and gif arrived" \
  || bad "stills/gifs that arrived: $(jq -r '.stills, .anims' <<< "$R" | paste -sd/), want $N/$N; failed: $(jq -c .failed <<< "$R")"
G=$(jq '[.gets[]] | add // 0' <<< "$S"); MAXG=$(jq '[.gets[]] | max // 0' <<< "$S")
[ "$G" = $N ] && [ "$MAXG" = 1 ] && ok "each gif crossed the link once ($G downloads for $N cards)" \
  || bad "$G downloads for $N cards (a gif fetched up to $MAXG times): a card's still and gif each fetched their own copy"
[ "$(ms "$R")" -le $BOUND ] && ok "the page's pictures in $(ms "$R") ms (≤ $BOUND); the screen's stills in $(jq -r .screenMs <<< "$R") ms" \
  || bad "the page's pictures took $(ms "$R") ms (bound $BOUND); the screen's stills $(jq -r .screenMs <<< "$R") ms, queue median $(jq -r .queueMed <<< "$R") ms, work median $(jq -r .workMed <<< "$R") ms"

echo "== 2. the same page again"
R=$(page 0 $N); echo "   $R"
G2=$(stats | jq '[.gets[]] | add // 0')
[ "$G2" = "$G" ] && ok "nothing fetched again" || bad "$((G2 - G)) gifs fetched again"
L2=$(lookups)
[ "$L2" = "$L1" ] && ok "nothing looked up for cached pictures" || bad "$((L2 - L1)) lookups of cdn.test for pictures already cached"
[ "$(jq -r .ok <<< "$R")" = $((2 * N)) ] && [ "$(ms "$R")" -le 1500 ] && ok "every picture from the cache in $(ms "$R") ms (≤ 1500)" \
  || bad "$(jq -r .ok <<< "$R") of $((2 * N)) pictures from the cache in $(ms "$R") ms (want all, ≤ 1500)"

echo "== 3. a page left while it loads, then the next page"
R=$(page 100 $N --abort-after 600); echo "   $R"
AT=$(jq -r .abortedAt <<< "$R")
sleep 3
# the left page's downloads the CDN served to the end after the page left (each ~0.9 s on the shared link: those running
# at 600 ms were mid-body), and those it saw stop
LATE=$(jq -s --argjson at "$AT" '[.[] | select(.path | test("^/ugc/1[0-9][0-9]/")) | select(.ev == "end" and .t > $at)] | length' "$T/cdn.log")
CUT=$(jq -s '[.[] | select(.path | test("^/ugc/1[0-9][0-9]/")) | select(.ev == "abort")] | length' "$T/cdn.log")
[ "$LATE" = 0 ] && [ "$CUT" -ge 1 ] && ok "the left page's downloads stopped ($CUT cut mid-way, none finished after it was left)" \
  || bad "$LATE of the left page's downloads ran to the end after it was left ($CUT cut): nobody waits for them"
R=$(page 200 $N); echo "   $R"
[ "$(jq -r .ok <<< "$R")" = $((2 * N)) ] && [ "$(ms "$R")" -le $BOUND ] && ok "the next page's pictures in $(ms "$R") ms (≤ $BOUND)" \
  || bad "the next page: $(jq -r .ok <<< "$R") of $((2 * N)) pictures in $(ms "$R") ms (want all, ≤ $BOUND)"

echo "== 4. still before trim: the stills of 6 cold gifs that open on black"
G0=$(stats | jq '[.gets[]] | add // 0')
PREV=$H/.cache/liascape/workshop_previews
SP=""
for c in 301 303 305 307 309 311; do
  ( u="$CDN/ugc/$c/lead.gif"; h=$(printf %s "$u" | sha256sum | cut -c1-24 | tr a-f A-F)
    code=$(curl -s -o /dev/null -w '%{http_code}' -m 30 "$MEDIA/still?u=$(jq -rn --arg u "$u" '$u|@uri')&w=640&token=$TOKEN")
    [ -f "$PREV/$h.gif" ] && echo "$c $code trimmed" || echo "$c $code early" ) > "$T/still-$c.txt" & SP="$SP $!"
done
wait $SP # these six only: the backend and the fake servers are this shell's children too
EARLY=$(cat "$T"/still-3*.txt | grep -c " 200 early"); STILLS=$(cat "$T"/still-3*.txt | grep -c " 200 ")
[ "$STILLS" = 6 ] && [ "$EARLY" -ge 3 ] && ok "still before trim: $EARLY of 6 stills answered before their gif's trim was done" \
  || bad "still before trim: $STILLS of 6 stills in, $EARLY answered before their gif's trim was done (want 6, ≥ 3): a still waits for the gif's trim ($(cat "$T"/still-3*.txt | paste -sd,))"
AN=0; for c in 301 303 305 307 309 311; do
  [ "$(curl -s -m 30 "$MEDIA/anim?u=$(jq -rn --arg u "$CDN/ugc/$c/lead.gif" '$u|@uri')&token=$TOKEN" | head -c 3)" = GIF ] && AN=$((AN + 1)); done
G4=$(( $(stats | jq '[.gets[]] | add // 0') - G0 ))
[ "$AN" = 6 ] && [ "$G4" = 6 ] && ok "their gifs: $AN of 6 served from the same $G4 downloads" \
  || bad "their gifs: $AN of 6 served, $G4 downloads for 6 cards (want 6 and 6)"

echo "== 5. a gif's trim cut off"
stopbe
# the backend's ffmpeg: reads its input at a tenth of real time for the step $T/slow names (a trim's 2.8 s gif then takes
# 28 s), fails at once for the one $T/fail names, and is the real one otherwise
mkdir -p "$T/ffbin"
cat > "$T/ffbin/ffmpeg" <<EOS
#!/usr/bin/env bash
slow=\$(cat "$T/slow" 2>/dev/null); fail=\$(cat "$T/fail" 2>/dev/null)
[ -n "\$fail" ] && [[ "\$*" == *"\$fail"* ]] && exit 1
args=()
for a in "\$@"; do
  [ "\$a" = -i ] && [ -n "\$slow" ] && [[ "\$*" == *"\$slow"* ]] && args+=(-readrate 0.1)
  args+=("\$a")
done
exec "$(command -v ffmpeg)" "\${args[@]}"
EOS
chmod +x "$T/ffbin/ffmpeg"
RPATH=$PATH
fresh() { PATH="$T/ffbin:$PATH"; startbe; PATH=$RPATH; }
anim() { curl -s -m 60 "$MEDIA/anim?u=$(jq -rn --arg u "$1" '$u|@uri')&token=$TOKEN"; }
trimmed() { # $1 = a served file: "trimmed" when it is a gif that doesn't open on black, "untrimmed" when it does
  [ "$(head -c 3 "$1")" = GIF ] || { echo "no gif"; return; }
  ffmpeg -nostdin -hide_banner -i "$1" -vf blackdetect=d=0.03:pix_th=0.10 -an -f null - 2>&1 | grep -q 'black_start:0 ' && echo untrimmed || echo trimmed
}
left() { find "$PREV" -type f -name "$1*" -printf '%f ' ; } # a gif's files in the cache, by the hash they are named after
LGIF=$XDG_DATA_HOME/liascape/library/imported/cut/preview.gif
mkdir -p "$(dirname "$LGIF")"; cp "$T/cdn/lead.gif" "$LGIF"
lhash() { printf %s "$LGIF|$(( ($(stat -c %Y "$LGIF") + 62135596800) * 10000000 ))" | sha256sum | cut -c1-24 | tr a-f A-F; }
touch -d @1700000000 "$LGIF" # whole seconds: the hash above counts in .NET's 100 ns ticks
uhash() { printf %s "$1" | sha256sum | cut -c1-24 | tr a-f A-F; }
[ "$(trimmed "$LGIF")" = untrimmed ] || bad "cut off: the fixture doesn't open on black (proved nothing)"
cut_off() { # $1 = label, $2 = the gif, $3 = its hash, $4 = the step cut off, $5 = stop | signal
  fresh; echo "$4" > "$T/slow"
  anim "$2" > /dev/null & local ap=$!
  local running="ffmpeg .*-readrate 0.1 -i $T/.*$4" fp=""
  for _ in $(seq 1 100); do fp=$(pgrep -f "$running") && break; sleep 0.1; done
  sleep 0.5
  [ -n "$fp" ] && kill -0 $fp 2>/dev/null || { bad "$1: the trim isn't running (proved nothing)"; }
  if [ "$5" = signal ]; then kill -TERM $fp; else stopbe; fi
  wait $ap 2>/dev/null
  rm -f "$T/slow"
  local files; files=$(left "$3")
  [ -z "$files" ] && ok "$1: nothing cached, no temporary left" || bad "$1: left in the cache: $files"
  [ "$5" = signal ] || fresh
  anim "$2" > "$T/served.gif"
  local got; got=$(trimmed "$T/served.gif")
  [ "$got" = trimmed ] && ok "$1: the next ask serves it trimmed" || bad "$1: the next ask serves: $got"
  [ "$(left "$3")" != "" ] || bad "$1: the served gif isn't in the cache under $3 (proved nothing)"
  stopbe
}
R1=$CDN/ugc/401/lead.gif R2=$CDN/ugc/403/lead.gif
cut_off "cut off by the stop, looking for the black start (a Workshop card)" "$R1" "$(uhash "$R1")" blackdetect stop
cut_off "cut off by the stop, re-encoding (a library gif)" "$LGIF" "$(lhash)" palettegen stop
touch -d @1700000100 "$LGIF"
cut_off "cut off by ffmpeg's own signal, looking for the black start (a library gif)" "$LGIF" "$(lhash)" blackdetect signal
cut_off "cut off by ffmpeg's own signal, re-encoding (a Workshop card)" "$R2" "$(uhash "$R2")" palettegen signal
fresh
for step in blackdetect palettegen; do
  echo $step > "$T/fail"; [ $step = blackdetect ] && u=$CDN/ugc/405/lead.gif || u=$CDN/ugc/407/lead.gif
  anim "$u" > "$T/served.gif"; rm -f "$T/fail"
  got=$(trimmed "$T/served.gif"); f=$(left "$(uhash "$u")")
  [ "$got" = untrimmed ] && [ "$f" = "$(uhash "$u").gif " ] && ok "an ffmpeg that fails by itself ($step): the untrimmed gif, kept" \
    || bad "an ffmpeg that fails by itself ($step): served $got, cached: $f (want the untrimmed gif, kept)"
done

echo "== 6. a hiccup of the CDN: asked once more"
still() { curl -s -o /dev/null -w '%{http_code}' -m 40 "$MEDIA/still?u=$(jq -rn --arg u "$1" '$u|@uri')&w=640&token=$TOKEN"; }
gets() { stats | jq ".gets[\"/ugc/$1/plain.gif\"] // 0"; }
hiccup() { # $1 = the CDN's number for it, $2 = label, $3 = the still's answer, $4 = downloads
  local got; got=$(still "$CDN/ugc/$1/plain.gif")
  [ "$got $(gets "$1")" = "$3 $4" ] && ok "hiccup, $2: the still answers $3 after $4 download(s)" \
    || bad "hiccup, $2: the still answered $got after $(gets "$1") download(s) (want $3 after $4)"
}
hiccup 901 "the connection breaks half-way" 200 2
anim "$CDN/ugc/901/plain.gif" > "$T/served.gif"
[ "$(stat -c %s "$T/served.gif") $(gets 901)" = "$(stat -c %s "$T/cdn/plain.gif") 2" ] && ok "hiccup: its gif whole, from the same download" \
  || bad "hiccup: its gif has $(stat -c %s "$T/served.gif") of $(stat -c %s "$T/cdn/plain.gif") bytes, $(gets 901) downloads"
hiccup 903 "a 503" 200 2
hiccup 905 "a 404" 502 1
hiccup 907 "a CDN that keeps failing" 502 2

echo "== 7. not a picture"
hiccup 909 "an error page with 200" 502 1
f=$(left "$(uhash "$CDN/ugc/909/plain.gif")")
[ -z "$f" ] && ok "not a picture: nothing kept" || bad "not a picture: kept as the preview: $f"
hiccup 909 "the picture after it" 200 2
n=911; for e in png jpg webp avif; do
  n=$((n + 2)); [ $e = avif ] && enc="-c:v libaom-av1 -cpu-used 8 -still-picture 1" || enc=""
  ffmpeg -nostdin -loglevel error -y -i "$T/cdn/plain.gif" -frames:v 1 $enc "$T/cdn/pic.$e" || { bad "ffmpeg can't make the $e (proved nothing)"; continue; }
  got=$(still "$CDN/ugc/$n/pic.$e"); [ "$got" = 200 ] && ok "a $e preview has its still" || bad "a $e preview's still answered $got"
done

echo "== 8. a full disk"
# the picture cache on a small disk of its own (this mount namespace only)
small() { mountpoint -q "$PREV" && [ "$(df --output=fstype,size -B1 "$PREV" | tail -1 | xargs)" = "tmpfs 8388608" ]; }
# fills the small disk but for $1 bytes; never any other
room() { small || { bad "no small disk at $PREV: nothing filled"; return 1; }; rm -f "$PREV/fill"; local free; free=$(df --output=avail -B1 "$PREV" | tail -1); head -c $((free - $1)) /dev/zero > "$PREV/fill"; }
lstill() { curl -s -o "$T/served.jpg" -w '%{http_code}' -m 40 "$MEDIA/still?u=$(jq -rn --arg u "$LGIF" '$u|@uri')&w=640&token=$TOKEN"; }
lend() { tail -c 2 "$T/served.jpg" | od -An -tx1 | tr -d ' \n'; }
mount -t tmpfs -o size=8m tmpfs "$PREV"
if small; then
  touch -d @1700000200 "$LGIF"; h=$(lhash)
  room 8192
  got=$(lstill); [ "$(stat -c %s "$PREV/fill")" -gt 1000000 ] || bad "the disk wasn't full (proved nothing)"
  [ "$got" = 502 ] && [ -z "$(left "$h")" ] && ok "a full disk: no half still" || bad "a full disk: the still answered $got, kept: $(left "$h")"
  # room for the gif as it came, not for its trim beside it
  room $(( $(stat -c %s "$LGIF") + 300000 ))
  anim "$LGIF" > /dev/null
  [ -z "$(left "$h")" ] && ok "a full disk: no half gif" || bad "a full disk: kept: $(left "$h")"
  rm -f "$PREV/fill"
  got=$(lstill); [ "$got $(lend)" = "200 ffd9" ] && ok "room again: the still whole" || bad "room again: the still answered $got, ends in $(lend) (want 200, ffd9)"
  anim "$LGIF" > "$T/served.gif"
  got="$(trimmed "$T/served.gif") $(tail -c 1 "$T/served.gif" | od -An -tx1 | tr -d ' ')"
  [ "$got" = "trimmed 3b" ] && ok "room again: the gif whole and trimmed" || bad "room again: the gif: $got (want trimmed, ending in 3b)"
else bad "can't mount the small disk: this part left out"; fi

stopbe
small && umount "$PREV"
grep -E "error|Exception" "$LOG" | head -5
echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
