#!/usr/bin/env bash
# Lets UwUDocs update itself from its web interface. Runs on the server as root, beside the container.
#
#   uwudocs-host.sh install [--container NAME]   set it up (or bring it up to date)
#   uwudocs-host.sh check                        how things stand, changes nothing
#   uwudocs-host.sh remove                       take it back out
#   uwudocs-host.sh task                         carry out a waiting job (systemd calls this)
#
# Why this exists: the container is read-only, without rights, and must never get the Docker socket,
# which would be the whole machine. So it cannot replace itself. It can leave one line in a directory
# the two share: "<id> update <latest|edge> <time>". Nothing else is understood, so somebody who took
# the container over can at most ask for the newest official UwUDocs.
#
# The container can also put a link wherever a name is in that directory. So nothing here opens a
# name there: the job is moved out first, and answers are written fresh and moved in.
#
# The script comes with the image (/usr/local/share/uwudocs-host.sh) and renews itself after an update.
# shellcheck disable=SC1111  # German quotes in what it says
set -uo pipefail
umask 027

IMAGE="${UWUDOCS_HOST_IMAGE:-ghcr.io/minifyx/uwudocs-server}"
IN_IMAGE=/usr/local/share/uwudocs-host.sh
BEFORE="$IMAGE:before-update"
STATE="${UWUDOCS_HOST_STATE:-/var/lib/uwudocs-host}"
BRIDGE="$STATE/bridge"
HELPER="${UWUDOCS_HOST_HELPER:-/usr/local/lib/uwudocs-host/helper}"
UNITS="${UWUDOCS_HOST_UNITS:-/etc/systemd/system}"
MARK="# uwudocs-host"
# A job older than this was meant for another day.
JOB_MAX_AGE=1800
# Seconds the new version may take to come up, moving its database on included.
HEALTHY_WAIT="${UWUDOCS_HOST_WAIT:-600}"

CONTAINER=uwudocs
# shellcheck source=/dev/null
[ -f "$STATE/host.conf" ] && . "$STATE/host.conf"

say() { printf '%s\n' "$1"; }
die() {
  printf 'Fehler: %s\n' "$1" >&2
  exit 1
}
label() { docker inspect --format "{{index .Config.Labels \"com.docker.compose.$1\"}}" "$CONTAINER" 2>/dev/null; }

# What compose knows about the running container: project, directory, files, service.
look() {
  docker inspect "$CONTAINER" >/dev/null 2>&1 || return 1
  project=$(label project)
  dir=$(label project.working_dir)
  files=$(label project.config_files)
  service=$(label service)
  [ -n "$project" ] && [ -d "$dir" ] && [ -n "$service" ]
}

compose() {
  local -a args=(-p "$project" --project-directory "$dir")
  local -a list
  local f
  IFS=, read -r -a list <<<"$files"
  for f in "${list[@]}"; do [ -f "$f" ] && args+=(-f "$f"); done
  docker compose "${args[@]}" "$@"
}

# ── answers for the web interface ─────────────────────────────────────────────────────────────
# Written fresh, then moved into place: a link planted under the name is replaced, never followed.
put() {
  local tmp
  tmp=$(mktemp "$STATE/put.XXXXXX") || return 1
  cat >"$tmp"
  chown 0:10001 "$tmp" 2>/dev/null
  chmod 0640 "$tmp"
  mv -fT "$tmp" "$BRIDGE/$1"
}

# State and reason are words from this script, so there is nothing to escape.
answer() {
  put log <"$STATE/log"
  printf '{"id":"%s","state":"%s","reason":"%s","at":%s}\n' "$job" "$1" "${2:-}" "$(date +%s)" | put state
}

# ── the update ────────────────────────────────────────────────────────────────────────────────
healthy() {
  local until=$((SECONDS + HEALTHY_WAIT)) now
  while [ "$SECONDS" -lt "$until" ]; do
    now=$(docker inspect --format '{{.State.Health.Status}} {{.RestartCount}}' "$CONTAINER" 2>/dev/null)
    case "$now" in
      "healthy "*) return 0 ;;
      *" 0") ;;
      # It crashes and is started again: waiting longer does not help.
      *" "[1-9]*) [ "${now##* }" -lt 3 ] || return 1 ;;
    esac
    sleep 2
  done
  return 1
}

# The services of this project made from our image: the server, and the agent if there is one.
ours() {
  docker ps --filter "label=com.docker.compose.project=$project" \
    --format '{{.Label "com.docker.compose.service"}} {{.Image}}' |
    while read -r name from; do
      case "$from" in "$IMAGE":* | "$IMAGE"@*) printf '%s\n' "$name" ;; esac
    done
  printf '%s\n' "$service"
}

# UWUDOCS_VERSION in .env, which the compose.yaml that comes with UwUDocs reads. Keeps mode and owner.
set_version() {
  local env="$dir/.env" tmp
  tmp=$(mktemp "$STATE/env.XXXXXX") || return 1
  [ -f "$env" ] && grep -v '^UWUDOCS_VERSION=' "$env" >"$tmp"
  printf 'UWUDOCS_VERSION=%s\n' "$1" >>"$tmp"
  cat "$tmp" >"$env"
  rm -f "$tmp"
}

restore_env() {
  $env_changed || return 0
  if [ -f "$STATE/env-before" ]; then cat "$STATE/env-before" >"$dir/.env"; else rm -f "$dir/.env"; fi
}

save_database() {
  rm -rf "${STATE:?}/db-before"
  mkdir -m 0700 "$STATE/db-before" && cp -a "$data"/uwudocs.sqlite3* "$STATE/db-before/"
}

restore_database() {
  rm -f "$data"/uwudocs.sqlite3 "$data"/uwudocs.sqlite3-wal "$data"/uwudocs.sqlite3-shm
  # The files, not the directory: with "db-before/." /data would take over its owner and mode, and
  # UwUDocs could not write there any more.
  cp -a "$STATE"/db-before/uwudocs.sqlite3* "$data/"
}

# Hundreds of megabytes for every update otherwise. Docker refuses while anything still uses it.
forget_before() { docker image rm "$BEFORE" >/dev/null 2>&1; }

update() {
  local want="$IMAGE:$1" old new data ran
  local env_changed=false
  local -a services
  look || {
    say "Container $CONTAINER nicht gefunden, oder er läuft nicht über Docker Compose."
    answer failed compose
    return
  }
  mapfile -t services < <(ours | sort -u)
  old=$(docker inspect --format '{{.Image}}' "$CONTAINER")
  data=$(docker inspect --format '{{range .Mounts}}{{if eq .Destination "/data"}}{{.Source}}{{end}}{{end}}' "$CONTAINER")
  ran=$(docker inspect --format '{{.Config.Image}}' "$CONTAINER")
  say "Läuft: $ran, gewünscht: $want"

  if ! grep -qxF "$want" <<<"$(compose config --images 2>/dev/null)"; then
    rm -f "$STATE/env-before"
    [ -f "$dir/.env" ] && cp -p "$dir/.env" "$STATE/env-before"
    env_changed=true
    set_version "$1"
    if ! grep -qxF "$want" <<<"$(compose config --images 2>/dev/null)"; then
      restore_env
      say "In der compose.yaml steht eine feste Version. Dort als Image $want eintragen."
      answer failed fixed
      return
    fi
  fi

  # A name for the image running now: Docker drops one without a name as soon as its container is gone.
  # Gone already when somebody fetched the new one by hand: then it is made from the container again.
  if ! docker tag "$old" "$BEFORE" 2>/dev/null && ! docker commit "$CONTAINER" "$BEFORE"; then
    restore_env
    say "Die laufende Version lässt sich nicht aufheben, ein Zurück wäre unmöglich. Einmal von Hand aktualisieren."
    answer failed image
    return
  fi
  say "Lade das neue Image …"
  answer running pull
  if ! compose pull --quiet "${services[@]}"; then
    restore_env
    forget_before
    answer failed pull
    return
  fi
  new=$(docker image inspect --format '{{.Id}}' "$want" 2>/dev/null)
  if [ "$new" = "$old" ]; then
    say "Es gibt kein neueres Image."
    forget_before
    answer "done" current
    return
  fi

  say "Halte UwUDocs an und sichere die Datenbank …"
  answer running restart
  compose stop "$service"
  if [ -z "$data" ] || ! save_database; then
    say "Die Datenbank ließ sich nicht sichern; es bleibt alles, wie es war."
    restore_env
    docker tag "$BEFORE" "$want"
    forget_before
    docker start "$CONTAINER"
    answer failed backup
    return
  fi

  say "Starte die neue Version …"
  if compose up -d --no-deps "${services[@]}" && healthy; then
    say "Die neue Version läuft."
    rm -rf "${STATE:?}/db-before"
    forget_before
    renew "$want"
    answer "done"
    return
  fi

  say "Die neue Version kommt nicht hoch. Ihre letzten Meldungen:"
  docker logs --tail 40 "$CONTAINER" 2>&1
  say "Zurück zur Version von vorher …"
  answer running rollback
  compose stop "$service"
  restore_database
  # The same name for the image from before, so a later "docker compose up" does not bring the broken
  # one back; the next update fetches the name anew.
  docker tag "$BEFORE" "$want"
  restore_env
  docker tag "$BEFORE" "$ran" 2>/dev/null
  compose up -d --no-deps "${services[@]}"
  if healthy; then
    forget_before
    rm -rf "${STATE:?}/db-before"
    say "Die Version von vorher läuft wieder, mit ihrer Datenbank."
    answer rolledBack
  else
    say "Auch die Version von vorher kommt nicht hoch. Die Datenbank von vor dem Update liegt in $STATE/db-before."
    answer failed down
  fi
}

task() {
  local line at now
  [ -e "$BRIDGE/job" ] || [ -L "$BRIDGE/job" ] || exit 0
  rm -rf "${STATE:?}/job"
  # Out of the shared directory first; only then is it looked at.
  mv -fT "$BRIDGE/job" "$STATE/job" || exit 1
  if [ -L "$STATE/job" ] || [ ! -f "$STATE/job" ]; then
    rm -rf "${STATE:?}/job"
    exit 0
  fi
  line=$(head -c 200 "$STATE/job" | head -n 1)
  rm -f "$STATE/job"
  [[ "$line" =~ ^([0-9a-f]{16})\ update\ (latest|edge)\ ([0-9]{10})$ ]] || exit 0
  job="${BASH_REMATCH[1]}"
  local channel="${BASH_REMATCH[2]}"
  at="${BASH_REMATCH[3]}"
  now=$(date +%s)
  : >"$STATE/log"
  if [ $((now - at)) -gt "$JOB_MAX_AGE" ]; then
    answer failed old
    exit 0
  fi
  answer running
  # Shown while it runs: what is written so far goes along with every answer.
  exec 3>&1 4>&2 >>"$STATE/log" 2>&1
  update "$channel"
  exec >&3 2>&4
  # It may hold somebody's secrets.
  rm -f "$STATE/env-before"
}

# ── setting it up ─────────────────────────────────────────────────────────────────────────────
units() {
  cat >"$UNITS/uwudocs-host.path" <<EOF
[Unit]
Description=UwUDocs: wait for an update asked for in the web interface

[Path]
PathExists=$BRIDGE/job

[Install]
WantedBy=multi-user.target
EOF
  cat >"$UNITS/uwudocs-host.service" <<EOF
[Unit]
Description=UwUDocs: carry out an update asked for in the web interface
After=docker.service
Wants=docker.service

[Service]
Type=oneshot
ExecStart=$HELPER task
TimeoutStartSec=60min
EOF
  chmod 0644 "$UNITS/uwudocs-host.path" "$UNITS/uwudocs-host.service"
  systemctl daemon-reload
}

# This script as it is in an image, in place of the installed one. The running copy ends as it began.
renew() {
  local tmp
  tmp=$(mktemp "$STATE/helper.XXXXXX") || return 1
  if docker run --rm --network none --entrypoint cat "$1" "$IN_IMAGE" >"$tmp" 2>/dev/null &&
    [ -s "$tmp" ] && bash -n "$tmp"; then
    install -D -m 0755 "$tmp" "$HELPER.new" && mv -fT "$HELPER.new" "$HELPER" && "$HELPER" units
    rm -f "$tmp"
    return 0
  fi
  rm -f "$tmp"
  return 1
}

install_all() {
  command -v systemctl >/dev/null 2>&1 || die "Das geht nur mit systemd."
  docker compose version >/dev/null 2>&1 || die "Docker Compose v2 fehlt."
  look || die "Der Container „$CONTAINER“ wurde nicht gefunden oder läuft nicht über Docker Compose. Anderer Name: --container NAME"

  install -d -m 0755 "$STATE"
  # Only root and the container (uid and gid 10001). setgid: what root writes here, the container can read.
  install -d -m 0770 "$BRIDGE"
  if ! chown 0:10001 "$BRIDGE" || ! chmod 2770 "$BRIDGE"; then die "$BRIDGE lässt sich nicht einrichten."; fi
  printf 'CONTAINER=%q\n' "$CONTAINER" >"$STATE/host.conf"
  renew "$(docker inspect --format '{{.Image}}' "$CONTAINER")" ||
    die "Dieses UwUDocs bringt den Helfer noch nicht mit. Erst einmal von Hand aktualisieren."
  systemctl enable --now uwudocs-host.path >/dev/null 2>&1 || die "Die systemd-Unit lässt sich nicht einschalten."
  say "Der Helfer ist eingerichtet."

  if sees; then
    say "Fertig. Updates gehen jetzt in UwUDocs unter „Version“."
    return
  fi
  wire || {
    cat <<EOF

Es fehlt noch ein Schritt: Trag in deiner Compose-Datei beim Dienst „$service“ unter volumes ein:

      - $BRIDGE:/host

und starte ihn mit „docker compose up -d“ neu.
EOF
    return
  }
  say "UwUDocs startet einmal neu, damit der Container den Helfer sieht …"
  compose up -d --no-deps "$service" || die "Der Neustart ist fehlgeschlagen, siehe oben."
  sees || die "Der Container sieht $BRIDGE nicht."
  say "Fertig. Updates gehen jetzt in UwUDocs unter „Version“."
}

sees() { grep -qw /host <<<"$(docker inspect --format '{{range .Mounts}}{{.Destination}} {{end}}' "$CONTAINER" 2>/dev/null)"; }

# The shared directory for the container, in the override file compose reads by itself. Somebody
# else's override file stays as it is, and so does a project started with files of its own choosing.
wire() {
  local f override="$dir/compose.override.yaml"
  local -a list
  IFS=, read -r -a list <<<"$files"
  for f in "${list[@]}"; do
    case "$f" in
      "$override") ;;
      "$dir/compose.yaml" | "$dir/compose.yml" | "$dir/docker-compose.yaml" | "$dir/docker-compose.yml") ;;
      *) return 1 ;;
    esac
  done
  for f in "$dir"/compose.override.y*ml "$dir"/docker-compose.override.y*ml; do
    if [ -e "$f" ] || [ -L "$f" ]; then
      [ "$f" = "$override" ] && [ ! -L "$f" ] && grep -qxF "$MARK" "$f" || return 1
    fi
  done
  cat >"$override" <<EOF
$MARK
# Lets UwUDocs ask for its updates. "uwudocs-host.sh remove" takes it out again.
services:
  $service:
    volumes:
      - $BRIDGE:/host
EOF
  chmod 0644 "$override"
  case ",$files," in *",$override,"*) ;; *) files="$files,$override" ;; esac
}

remove_all() {
  systemctl disable --now uwudocs-host.path >/dev/null 2>&1
  rm -f "$UNITS/uwudocs-host.path" "$UNITS/uwudocs-host.service"
  systemctl daemon-reload
  if look && [ -f "$dir/compose.override.yaml" ] && grep -qxF "$MARK" "$dir/compose.override.yaml"; then
    rm -f "$dir/compose.override.yaml"
    compose up -d --no-deps "$service"
  elif sees; then
    say "Die Zeile mit $BRIDGE:/host steht noch in deiner Compose-Datei; die nimmst du selbst heraus."
  fi
  if [ -d "$STATE/db-before" ]; then
    say "In $STATE/db-before liegt noch eine Datenbank von vor einem Update; der Ordner bleibt."
  else
    rm -rf "${STATE:?}"
  fi
  rm -rf "$(dirname "$HELPER")"
  say "Der Helfer ist entfernt."
}

check() {
  say "Helfer:    $([ -x "$HELPER" ] && echo eingerichtet || echo fehlt)"
  say "systemd:   $(systemctl is-active uwudocs-host.path 2>/dev/null)"
  say "Container: $(look && sees && echo "sieht den Helfer" || echo "sieht den Helfer nicht")"
}

command="${1:-}"
shift || true
while [ $# -gt 0 ]; do
  case "$1" in
    --container)
      CONTAINER="${2:-}"
      [[ "$CONTAINER" =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || die "--container braucht den Namen des Containers."
      shift 2
      ;;
    *) die "Unbekannte Option: $1" ;;
  esac
done
[ "$(id -u)" -eq 0 ] || die "Bitte als root ausführen (sudo)."
case "$command" in
  install) install_all ;;
  units) units ;;
  task) task ;;
  check) check ;;
  remove) remove_all ;;
  *) die "install, check oder remove?" ;;
esac
