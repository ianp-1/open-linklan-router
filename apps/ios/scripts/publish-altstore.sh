#!/usr/bin/env bash
set -euo pipefail

site="$1"
remote="$2"
checkout="$3"
mkdir -p "$checkout"
cd "$checkout"
git init --initial-branch=gh-pages
git remote add origin "$remote"
git sparse-checkout init --no-cone
git sparse-checkout set --no-cone '/.nojekyll'
if git ls-remote --exit-code --heads origin gh-pages; then
  started=$SECONDS
  git fetch --depth=1 --filter=blob:none --no-tags origin gh-pages
  git switch --detach FETCH_HEAD
  echo "AltStore fetch and checkout: $((SECONDS - started)) seconds"
else
  result=$?
  [[ "$result" == 2 ]]
fi

# Only open-linklan/ belongs to this publisher; altstore-repo catalog owns source.json.
git config user.name "${ALTSTORE_GIT_NAME:-AltStore publisher}"
git config user.email "${ALTSTORE_GIT_EMAIL:-altstore-publisher@noreply.local}"
for attempt in 1 2 3; do
  mkdir -p open-linklan
  cp -a "$site/open-linklan/." open-linklan/
  touch .nojekyll
  git add --sparse -- .nojekyll open-linklan/
  git diff --cached --quiet && exit 0
  git commit -m 'chore: publish OpenLinklan AltStore files'
  started=$SECONDS
  if git push origin HEAD:refs/heads/gh-pages; then
    echo "AltStore push: $((SECONDS - started)) seconds"
    exit 0
  fi
  echo "AltStore repository changed; retrying ($attempt/3)"
  git fetch --depth=1 --filter=blob:none --no-tags origin gh-pages
  git reset --hard FETCH_HEAD
done
exit 1
