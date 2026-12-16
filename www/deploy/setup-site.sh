#!/usr/bin/env bash
# setup-site.sh - publish the static TinyEditor website (www/site) on the web host.
# Owner-run ONCE as the deploy user (never root; sudo is called where needed).
# Idempotent: re-run it any time (git pull + verify). A plain site update only needs
#   cd /opt/editor.tinyapplication.com && git pull --ff-only
#
# The checkout is a SPARSE clone of the public repository with only www/site (the built
# pages) and www/deploy (these scripts). Uploaded release files wait in <checkout>/incoming/
# (outside www/site, so nginx never serves them) until publish-release.sh moves them to
# www/site/download/files/. nginx serves www/site read-only, TLS by Let's Encrypt.
#
# Exit: 0 live over https | 1 a step failed | 4 DNS does not point at this host yet
set -uo pipefail

REPO_URL="https://github.com/krisztianlukacs/TinyEditor.git"
FQDN="editor.tinyapplication.com"
CHECKOUT="${TE_SITE_DIR:-/opt/editor.tinyapplication.com}"
ROOT="$CHECKOUT/www/site"

fail() { echo "FAILED: $*"; exit 1; }

[ "$(id -u)" -ne 0 ] || fail "run as the deploy user, not root"
command -v git >/dev/null || fail "git missing"
command -v curl >/dev/null || fail "curl missing"
command -v python3 >/dev/null || fail "python3 missing (publish-release.sh needs it)"

echo "== 1/4 checkout ($CHECKOUT, sparse: www/site www/deploy)"
if [ -d "$CHECKOUT/.git" ]; then
  git -C "$CHECKOUT" pull --ff-only || fail "git pull failed in $CHECKOUT"
else
  sudo install -d -o "$(id -un)" -g "$(id -gn)" -m 755 "$CHECKOUT" || fail "cannot create $CHECKOUT"
  git clone --filter=blob:none --no-checkout "$REPO_URL" "$CHECKOUT" || fail "clone failed"
  git -C "$CHECKOUT" sparse-checkout set www/site www/deploy || fail "sparse-checkout failed"
  git -C "$CHECKOUT" checkout main || fail "checkout main failed"
fi
[ -f "$ROOT/index.html" ] || fail "$ROOT/index.html missing after checkout"
mkdir -p "$ROOT/download/files" "$CHECKOUT/incoming" || fail "cannot create the download and incoming directories"
chmod -R a+rX "$CHECKOUT/www" || fail "cannot make the site readable for nginx"
chmod 755 "$CHECKOUT" "$CHECKOUT/incoming"
echo "   checkout: main @ $(git -C "$CHECKOUT" rev-parse --short HEAD), $(find "$ROOT" -type f | wc -l) files"

echo "== 2/4 DNS ($FQDN must resolve to this host)"
resolved="$(getent ahostsv4 "$FQDN" | awk '{print $1}' | sort -u)"
mine="$(hostname -I 2>/dev/null | tr ' ' '\n' | grep -E '^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$' || true)"
match=0
for ip in $resolved; do
  if printf '%s\n' "$mine" | grep -qx "$ip"; then match=1; fi
done
if [ "$match" -ne 1 ]; then
  echo "   $FQDN resolves to '${resolved:-nothing}', which is none of this host's IPv4 addresses."
  echo "RESULT: INCOMPLETE (exit 4) - add the DNS A record for $FQDN pointing at this host, wait for it to propagate, then re-run this script."
  exit 4
fi
echo "   ok: $resolved"

echo "== 3/4 nginx + TLS"
sudo "$CHECKOUT/www/deploy/provision-nginx-vhost.sh" --fqdn "$FQDN" --static-root "$ROOT" \
  || fail "provision-nginx-vhost.sh failed (message above)"

echo "== 4/4 verify https://$FQDN/health.json"
code=""
for _ in $(seq 1 15); do
  code="$(curl -sS -o /dev/null -m 5 -w '%{http_code}' "https://$FQDN/health.json" 2>/dev/null || true)"
  [ "$code" = "200" ] && break
  sleep 1
done
echo "   https://$FQDN/health.json -> ${code:-no answer}"
[ "$code" = "200" ] || fail "the site does not answer 200 on /health.json"

echo "RESULT: OK - the site is live. Later updates: cd $CHECKOUT && git pull --ff-only"
exit 0
