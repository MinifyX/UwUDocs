#!/bin/sh
# Tries uwudocs-host.sh out for real, with small stand-ins for the image, in a Docker of its own:
#
#   docker run --rm --privileged -v "$PWD/deploy:/deploy:ro" docker:29-dind sh /deploy/test-host.sh
#
# Covers: setting it up, an update, nothing newer, a version that does not come up (back to the one
# before, with its database), a job that is none, and links planted in the shared directory.
set -eu
[ -f /.dockerenv ] || { echo "only inside a container of its own (see above)"; exit 1; }
apk add -q bash coreutils >/dev/null
# The image points the client at another container otherwise.
export DOCKER_HOST=unix:///var/run/docker.sock
unset DOCKER_TLS_VERIFY DOCKER_CERT_PATH
dockerd >/tmp/dockerd.log 2>&1 &
for _ in $(seq 60); do docker info >/dev/null 2>&1 && break; sleep 0.5; done
docker info >/dev/null || { tail /tmp/dockerd.log; exit 1; }
docker run -d --name registry -p 127.0.0.1:5000:5000 registry:2 >/dev/null 2>/tmp/registry.log || { cat /tmp/registry.log; exit 1; }

export UWUDOCS_HOST_IMAGE=127.0.0.1:5000/uwudocs-server UWUDOCS_HOST_WAIT=20
I=$UWUDOCS_HOST_IMAGE
# No systemd in here: what it would do is done by calling "task".
printf '#!/bin/sh\nexit 0\n' >/usr/local/bin/systemctl
chmod +x /usr/local/bin/systemctl
mkdir -p /etc/systemd/system /build /srv/uwudocs/data
chown 10001:10001 /srv/uwudocs/data

image() { # <version> <what it does with the database>
  cp /deploy/uwudocs-host.sh /build/uwudocs-host.sh
  echo "# $1" >>/build/uwudocs-host.sh
  cat >/build/Dockerfile <<EOF
FROM alpine:3
COPY uwudocs-host.sh /usr/local/share/uwudocs-host.sh
USER 10001:10001
HEALTHCHECK --interval=1s --start-period=1s CMD test -f /tmp/up
CMD $2
EOF
  # Under another name of the same registry: "edge" here must only change by fetching it.
  docker build -q -t "localhost:5000/uwudocs-server:edge" /build >/dev/null
  docker push -q "localhost:5000/uwudocs-server:edge" >/dev/null
}
GOOD='echo VERSION >/data/uwudocs.sqlite3 && touch /tmp/up; exec sleep 9999'

cat >/srv/uwudocs/compose.yaml <<EOF
services:
  uwudocs:
    image: $I:\${UWUDOCS_VERSION:-latest}
    container_name: uwudocs
    restart: unless-stopped
    stop_grace_period: 1s
    volumes:
      - ./data:/data
EOF
echo "UWUDOCS_VERSION=edge" >/srv/uwudocs/.env

H=/usr/local/lib/uwudocs-host/helper
B=/var/lib/uwudocs-host/bridge
n=0
ask() { # <line without id and time>
  n=$((n + 1))
  id=$(printf '%016x' "$n")
  printf '%s %s %s\n' "$id" "$1" "$(date +%s)" >"$B/job"
  "$H" task
}
state() { sed -E 's/.*"id":"0*([0-9a-f]+)".*"state":"([^"]*)","reason":"([^"]*)".*/\1 \2 \3/' "$B/state"; }
is() { # <what> <want> <got>
  if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: want '$2', got '$3'"; cat "$B/log" 2>/dev/null; exit 1; fi
}
db() { cat /srv/uwudocs/data/uwudocs.sqlite3; }

image 1 "$(echo "$GOOD" | sed s/VERSION/v1/)"
docker compose --project-directory /srv/uwudocs up -d 2>/dev/null

docker run --rm --entrypoint cat "$I:edge" /usr/local/share/uwudocs-host.sh | bash -s install >/tmp/install 2>&1 || { cat /tmp/install; exit 1; }
is "container sees the directory" "/host" "$(docker inspect --format '{{range .Mounts}}{{.Destination}} {{end}}' uwudocs | grep -o /host)"
is "the container may write there" "0" "$(docker exec uwudocs touch /host/x >/dev/null 2>&1; echo $?)"
docker run --rm --entrypoint cat "$I:edge" /usr/local/share/uwudocs-host.sh | bash -s install >/tmp/install 2>&1
is "setting up twice" "0" "$?"

ask "update edge"
is "nothing newer" "1 done current" "$(state)"

image 2 "$(echo "$GOOD" | sed s/VERSION/v2/)"
ask "update edge"
is "update" "2 done " "$(state)"
is "the new one runs" "v2" "$(db)"
is "the helper came along" "# 2" "$(tail -n 1 $H)"
is "the container can read the answer" "0" "$(docker exec uwudocs cat /host/state /host/log >/dev/null; echo $?)"
is "nor the old image" "no" "$(docker image inspect "$I:before-update" >/dev/null 2>&1 && echo yes || echo no)"
is "no database left behind" "no" "$([ -e /var/lib/uwudocs-host/db-before ] && echo yes || echo no)"

image 3 'echo v3 >/data/uwudocs.sqlite3; echo Migration kaputt; exit 1'
ask "update edge"
is "back to the one before" "3 rolledBack " "$(state)"
is "with its database" "v2" "$(db)"
is "the data directory still belongs to UwUDocs" "10001" "$(stat -c %u /srv/uwudocs/data)"
is "what went wrong is in the log" "yes" "$(grep -q 'Migration kaputt' "$B/log" && echo yes || echo no)"
docker compose --project-directory /srv/uwudocs up -d 2>/dev/null
is "and it stays after compose up" "v2" "$(sleep 2; db)"

image 4 "$(echo "$GOOD" | sed s/VERSION/v4/)"
ask "update edge"
is "the next one works again" "4 done " "$(state)"
is "and runs" "v4" "$(db)"

image 5 "$(echo "$GOOD" | sed s/VERSION/v5/)"
docker pull -q "$I:edge" >/dev/null
ask "update edge"
is "also when somebody fetched it by hand before" "5 done " "$(state)"
is "and runs" "v5" "$(db)"

ask "update edge; reboot"
is "nothing but the known line" "5 done " "$(state)"
ln -sf /etc/shadow "$B/job"
"$H" task
is "a link is no job" "5 done " "$(state)"
before=$(sha256sum /etc/passwd)
ln -sfn /etc/passwd "$B/state"
ln -sfn /etc/passwd "$B/log"
ask "update edge"
is "an answer goes over a link, not through it" "$before" "$(sha256sum /etc/passwd)"
is "and arrives" "7 done current" "$(state)"

# shellcheck disable=SC2016  # the text of the file, not a variable
sed -i 's/\${UWUDOCS_VERSION:-latest}/edge/' /srv/uwudocs/compose.yaml
ask "update latest"
is "a version fixed in compose.yaml" "8 failed fixed" "$(state)"
is ".env as before" "UWUDOCS_VERSION=edge" "$(cat /srv/uwudocs/.env)"

"$H" remove >/dev/null 2>&1
is "removed" "no no" "$([ -e $B ] && echo yes || echo no) $([ -e $H ] && echo yes || echo no)"
is "UwUDocs runs on" "running" "$(docker inspect --format '{{.State.Status}}' uwudocs)"
echo "all fine"
