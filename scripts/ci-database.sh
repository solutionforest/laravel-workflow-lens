#!/usr/bin/env bash
# Start a throwaway database container, run the database tests against it, and remove it.
# `services:` can't be used: the self-hosted runner itself runs in a container.
# Usage: ci-database.sh postgres:16|mysql:8|mariadb:10.11
set -euo pipefail
image=$1
case $image in
  postgres:*) port=5432 feature=postgres scheme=postgres ;;
  mysql:*)    port=3306 feature=mysql    scheme=mysql ;;
  mariadb:*)  port=3306 feature=mysql    scheme=mariadb ;;
  *) echo "unknown image $image" >&2; exit 2 ;;
esac

command -v docker >/dev/null || { echo "::error::the runner has no docker CLI"; exit 1; }
docker info >/dev/null || { echo "::error::the runner cannot reach a docker daemon"; exit 1; }

name="lens-db-${GITHUB_RUN_ID:-local}-${GITHUB_RUN_ATTEMPT:-0}-${image//[:.]/-}"
trap 'docker rm -fv "$name" >/dev/null 2>&1 || true' EXIT
# Credentials for a container that lives only as long as this script.
docker run -d --name "$name" -p "127.0.0.1::$port" \
  -e POSTGRES_USER=lens -e POSTGRES_PASSWORD=lens -e POSTGRES_DB=lens \
  -e MYSQL_USER=lens -e MYSQL_PASSWORD=lens -e MYSQL_DATABASE=lens -e MYSQL_RANDOM_ROOT_PASSWORD=yes \
  "$image" >/dev/null

# Ready once it answers over TCP; the images' first-boot setup server listens on a socket only.
ready() {
  case $image in
    postgres:*) docker exec "$name" pg_isready -h 127.0.0.1 -U lens ;;
    mysql:*)    docker exec "$name" mysql -h127.0.0.1 -ulens -plens lens -e 'select 1' ;;
    mariadb:*)  docker exec "$name" mariadb -h127.0.0.1 -ulens -plens lens -e 'select 1' ;;
  esac >/dev/null 2>&1
}
for _ in $(seq 90); do ready && break; sleep 2; done
ready || { echo "::error::$image never became ready"; docker logs --tail 50 "$name"; exit 1; }

# The daemon may publish on this host's loopback, or only be reachable by container address.
mapped=$(docker port "$name" "$port/tcp" | head -n1)
address=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$name")
for target in "$mapped" "$address:$port"; do
  if timeout 3 bash -c "</dev/tcp/${target%:*}/${target##*:}" 2>/dev/null; then
    echo "testing $image at $target"
    LENS_TEST_DATABASE_URL="$scheme://lens:lens@$target/lens" cargo test --features "$feature" --lib
    exit
  fi
done
echo "::error::cannot connect to $image at $mapped or $address:$port"
exit 1
