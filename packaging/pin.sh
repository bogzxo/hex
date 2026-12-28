#!/usr/bin/env bash
# Writes the commits of Horizon and HIDL that lie beside this repository into build.env, so that GitHub builds the programs from the same source.
# To be run before the last commit of a release. Both have to be pushed before this repository is.
set -euo pipefail
cd "$(dirname "$0")/.."
for pair in HORIZON=horizon HIDL=hidl; do
  line=${pair%=*} name=${pair#*=}
  if [ -n "$(git -C "../$name" status --porcelain --untracked-files=no)" ]; then
    echo "../$name has changes that aren't committed" >&2
    exit 1
  fi
  sed -i.old "s/^$line=.*/$line=$(git -C "../$name" rev-parse HEAD)/" packaging/build.env
  rm packaging/build.env.old
done
cat packaging/build.env
