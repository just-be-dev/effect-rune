#!/usr/bin/env bash
# One-time npm setup for OIDC trusted publishing (CONTRIBUTING.md, "Packing and releasing").
#
# npm can only trust a workflow for a package that already exists, so this:
#   1. publishes a placeholder 0.0.0 of each package that is not on the registry yet
#      (`--access public --tag bootstrap`), then
#   2. trusts .github/workflows/release.yml in just-be-dev/effect-rune (environment `npm`) to
#      publish each package (`npm trust github ... --allow-publish`).
# After this, release.yml publishes with no token. Run it once, locally, after `npm login`
# (an account with 2FA and publish rights on @just-be). It is idempotent: packages that exist
# are not published again and packages that already trust release.yml are skipped.
#
# usage: scripts/npm-bootstrap.sh [--dry-run]
#   --dry-run  change nothing: print what would happen (placeholders go through
#              `npm publish --dry-run`)
#
# The placeholder never becomes `latest` for long: the registry gives a new package's first
# version `latest` whatever its tag, and release.yml publishes 0.1.0 without `--tag`, which
# moves `latest` to 0.1.0 (the job checks that). `bootstrap` stays on 0.0.0.
set -euo pipefail

REPO=just-be-dev/effect-rune
WORKFLOW=release.yml
ENVIRONMENT=npm
REPO_URL="git+https://github.com/$REPO.git"
NPM_TRUST_MIN=11.15.0

dry=0
for a in "$@"; do
  case "$a" in
    --dry-run) dry=1 ;;
    -h | --help) sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "npm-bootstrap: unknown argument $a (usage: $0 [--dry-run])" >&2; exit 2 ;;
  esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
say() { printf 'npm-bootstrap: %s\n' "$*"; }
run() {
  printf '+ %s\n' "$*"
  "$@"
}

# `a >= b` for x.y.z versions.
version_ge() {
  [ "$(printf '%s\n%s\n' "$1" "$2" | sort -t. -k1,1n -k2,2n -k3,3n | head -1)" = "$2" ]
}

npm_version="$(npm --version)"
if ! version_ge "$npm_version" "$NPM_TRUST_MIN"; then
  say "npm $npm_version is too old: \`npm trust\` needs npm $NPM_TRUST_MIN or later."
  say "upgrade with: npm install -g npm@latest"
  [ "$dry" = 1 ] || exit 1
fi

registry="$(npm config get registry)"
say "registry $registry, npm $npm_version$([ "$dry" = 1 ] && echo ', dry run (nothing changes)')"
if user="$(npm whoami 2>/dev/null)"; then
  say "logged in as $user"
elif [ "$dry" = 1 ]; then
  say "not logged in (fine for a dry run; run \`npm login\` before the real one)"
else
  say "not logged in: run \`npm login\` first"
  exit 1
fi

# The package names: the library and one per platform (packages/effect-rune/cli/platform.js,
# the list scripts/pack.mjs packs).
# shellcheck disable=SC2016
platforms="$(cd "$root" && node --input-type=module -e \
  'import { PLATFORMS } from "./packages/effect-rune/cli/platform.js"; console.log(PLATFORMS.map(p => p.name).join(" "))')"
packages=("@just-be/effect-rune")
for p in $platforms; do packages+=("@just-be/effect-rune-$p"); done
say "packages: ${packages[*]}"

# 0 if `pkg` is on the registry, 1 if npm says 404; anything else stops the script.
exists() {
  local out
  if out="$(npm view "$1" name 2>&1)"; then return 0; fi
  if grep -q "E404" <<<"$out"; then return 1; fi
  say "npm view $1 failed:"
  printf '%s\n' "$out" >&2
  exit 1
}

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Writes the placeholder package for `pkg` into a fresh folder and prints its path.
placeholder() {
  local pkg="$1" dir
  dir="$work/$(echo "$pkg" | tr '@/' '__')"
  mkdir -p "$dir"
  cp "$root/LICENSE" "$dir/LICENSE"
  # Single quotes on purpose: the JS reads PKG and REPO_URL from the environment.
  # shellcheck disable=SC2016
  (cd "$dir" && PKG="$pkg" REPO_URL="$REPO_URL" node -e '
    const fs = require("node:fs")
    fs.writeFileSync("package.json", JSON.stringify({
      name: process.env.PKG,
      version: "0.0.0",
      description: "Placeholder so npm trusted publishing can be set up; see 0.1.0 and later.",
      license: "MIT",
      repository: { type: "git", url: process.env.REPO_URL },
      files: ["README.md", "LICENSE"]
    }, null, 2) + "\n")
    fs.writeFileSync("README.md",
      `# ${process.env.PKG}\n\nPlaceholder, see 0.1.0+. This 0.0.0 exists only so npm trusted publishing ` +
      `could be configured for the package before its first real release.\n\n` +
      `https://github.com/just-be-dev/effect-rune\n`)
  ')
  echo "$dir"
}

say "step 1: placeholder 0.0.0 for packages not on the registry"
missing=()
for pkg in "${packages[@]}"; do
  if exists "$pkg"; then
    say "$pkg exists, not publishing a placeholder"
    continue
  fi
  missing+=("$pkg")
  dir="$(placeholder "$pkg")"
  if [ "$dry" = 1 ]; then
    say "$pkg is not on the registry; would publish this placeholder (npm publish --dry-run):"
    (cd "$dir" && run npm publish --access public --tag bootstrap --dry-run)
  else
    say "$pkg is not on the registry; publishing the placeholder"
    (cd "$dir" && run npm publish --access public --tag bootstrap)
  fi
done

say "step 2: trust $REPO's $WORKFLOW (environment $ENVIRONMENT) to publish each package"
first=1
for pkg in "${packages[@]}"; do
  cmd=(npm trust github "$pkg" --file "$WORKFLOW" --repo "$REPO" --env "$ENVIRONMENT" --allow-publish -y)
  if [ "$dry" = 1 ] && [[ " ${missing[*]-} " == *" $pkg "* ]]; then
    say "$pkg: would run (after its placeholder exists):"
    printf '  %s\n' "${cmd[*]}"
    continue
  fi
  # Creating a trust that already exists is an error, so look first.
  if ! list="$(npm trust list "$pkg" --json 2>&1)"; then
    if [ "$dry" = 1 ]; then
      say "$pkg: cannot list its trusts here ($(head -1 <<<"$list")); would run:"
      printf '  %s\n' "${cmd[*]}"
      continue
    fi
    say "npm trust list $pkg failed:"
    printf '%s\n' "$list" >&2
    exit 1
  fi
  if grep -q "$WORKFLOW" <<<"$list" && grep -q "$REPO" <<<"$list"; then
    say "$pkg already trusts $REPO's $WORKFLOW"
    continue
  fi
  if grep -q '"id"' <<<"$list"; then
    say "$pkg has a different trusted publisher; npm allows one per package. Revoke it first:"
    say "  npm trust list $pkg   then   npm trust revoke $pkg --id <id>"
    exit 1
  fi
  if [ "$dry" = 1 ]; then
    say "$pkg: would run:"
    printf '  %s\n' "${cmd[*]}"
    continue
  fi
  # npm asks for a 2-second gap between trust calls (rate limits).
  [ "$first" = 1 ] || sleep 2
  first=0
  run "${cmd[@]}"
done

if [ "$dry" = 1 ]; then
  say "dry run done; nothing was published or trusted"
else
  say "done. Release with Actions -> Release -> Run workflow, publish checked (no npm token needed)."
fi
