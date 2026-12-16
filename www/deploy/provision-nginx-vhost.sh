#!/usr/bin/env bash
# ============================================================================
# provision-nginx-vhost.sh — nginx reverse proxy + Let's Encrypt TLS for a
# fleet service that already runs on a local host port.
# ============================================================================
#
# Generic on purpose: every fleet service needs exactly this vhost shape
# (loopback upstream behind nginx+TLS, per reference/aldomain-setup-agent.md).
# Lives in fleettools so a fix is made once, not once per repo.
#
# Two shapes, one vhost template:
#   --upstream-port <port>   reverse proxy to a service on a local port
#   --static-root <dir>      serve files straight off disk (a viewer page, a
#                            generated report, a docs build) with no app behind it
#
# Usage (on the production host, as a user with sudo):
#   sudo ./provision-nginx-vhost.sh --fqdn <domain> --upstream-port <port> [--email <addr>]
#   sudo ./provision-nginx-vhost.sh --fqdn <domain> --static-root <dir> --basic-auth <htpasswd>
#   sudo ./provision-nginx-vhost.sh --fqdn <domain> --upstream-port <port> --dry-run
#
# Idempotent: safe to re-run. An existing vhost is rewritten; an existing
# certificate is reused rather than reissued (Let's Encrypt rate-limits
# duplicate issuance, and a re-run during debugging is exactly how you hit it).
#
# WHAT THIS DOES NOT DO: it does not authenticate anything. nginx terminates TLS
# and forwards every request. If the upstream app has no auth, publishing a
# domain in front of it makes it easier to find, not safer. Check that before
# running, or accept it knowingly.
set -euo pipefail

FQDN=""
UPSTREAM_PORT=""
STATIC_ROOT=""
INDEX_FILE="index.html"
VERIFY_PATH=""
EMAIL=""
DRY_RUN=0
REMOVE=0
DENY_PATHS=()
PUBLIC_PATHS=()
BASIC_AUTH_FILE=""
MAX_BODY="16m"
STREAM=0

die() { echo "ERROR: $*" >&2; exit 1; }
log() { echo "[$(date '+%H:%M:%S')] $*"; }

usage() {
    cat <<'USAGE'
Usage: sudo provision-nginx-vhost.sh --fqdn <domain> --upstream-port <port> [options]

  --fqdn <domain>          e.g. app.example.com
  --upstream-port <port>   local port the service already listens on, e.g. 8088
                           (mutually exclusive with --static-root)
  --static-root <dir>      serve this directory as static files instead of
                           proxying — for a page with no app behind it
  --index <file>           index document for --static-root (default index.html)
  --verify-path <path>     path the final check requests (default: /health for a
                           proxied service, / for a static root)
  --email <addr>           certbot registration address (default: the existing
                           certbot account, or --register-unsafely-without-email)
  --deny-path <path>       return 404 for this exact location instead of
                           proxying it (repeatable). Use it for diagnostics that
                           must stay host-local, e.g. --deny-path /health/deep
  --basic-auth <file>      require HTTP basic auth for everything except the
                           paths given with --public-path, using this htpasswd
                           file (create it with: htpasswd -c <file> <user>)
  --public-path <path>     exempt this exact location from --basic-auth
                           (repeatable). Typically --public-path /health so
                           uptime monitoring can reach it without a credential
  --max-body <size>        nginx client_max_body_size (default 16m). Raise it for
                           a service that accepts big uploads, e.g. 32m for an
                           API whose own limit is 30 MiB — nginx must not be the
                           tighter limit, or the app's own error never appears
  --stream                 stream request and response bodies straight through
                           (proxy_request_buffering off, proxy_buffering off,
                           600s timeouts) — for upload/download services that move
                           large bodies; without it nginx spools them to temp files
  --remove                tear down the vhost and certificate for --fqdn
                           (--upstream-port not needed)
  --dry-run                print what would happen, change nothing
  -h, --help               this text
USAGE
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --fqdn)           [[ $# -ge 2 ]] || die "--fqdn needs a value"; FQDN="$2"; shift ;;
        --upstream-port)  [[ $# -ge 2 ]] || die "--upstream-port needs a value"; UPSTREAM_PORT="$2"; shift ;;
        --static-root)    [[ $# -ge 2 ]] || die "--static-root needs a value"; STATIC_ROOT="$2"; shift ;;
        --index)          [[ $# -ge 2 ]] || die "--index needs a value"; INDEX_FILE="$2"; shift ;;
        --verify-path)    [[ $# -ge 2 ]] || die "--verify-path needs a value"; VERIFY_PATH="$2"; shift ;;
        --email)          [[ $# -ge 2 ]] || die "--email needs a value"; EMAIL="$2"; shift ;;
        --deny-path)      [[ $# -ge 2 ]] || die "--deny-path needs a value"; DENY_PATHS+=("$2"); shift ;;
        --public-path)    [[ $# -ge 2 ]] || die "--public-path needs a value"; PUBLIC_PATHS+=("$2"); shift ;;
        --basic-auth)     [[ $# -ge 2 ]] || die "--basic-auth needs a value"; BASIC_AUTH_FILE="$2"; shift ;;
        --max-body)       [[ $# -ge 2 ]] || die "--max-body needs a value"; MAX_BODY="$2"; shift ;;
        --stream)         STREAM=1 ;;
        --remove)         REMOVE=1 ;;
        --dry-run)       DRY_RUN=1 ;;
        -h|--help)        usage; exit 0 ;;
        *)                die "unknown flag: $1" ;;
    esac
    shift
done

[[ -n "$FQDN" ]] || { usage >&2; die "--fqdn is required"; }
[[ "$MAX_BODY" =~ ^[0-9]+[kKmMgG]?$ ]] || die "--max-body must look like 16m / 512k / 1g, got '$MAX_BODY'"
if [[ $REMOVE -eq 0 ]]; then
    # Exactly one mode. Accepting both would leave the reader guessing which one
    # the template used, and the answer would live only in the rendered file.
    if [[ -n "$UPSTREAM_PORT" && -n "$STATIC_ROOT" ]]; then
        die "--upstream-port and --static-root are mutually exclusive — pick the one that describes what is behind this name"
    fi
    if [[ -z "$UPSTREAM_PORT" && -z "$STATIC_ROOT" ]]; then
        usage >&2; die "one of --upstream-port or --static-root is required"
    fi
    if [[ -n "$UPSTREAM_PORT" ]]; then
        [[ "$UPSTREAM_PORT" =~ ^[0-9]+$ ]] || die "--upstream-port must be numeric, got '$UPSTREAM_PORT'"
        [[ -n "$VERIFY_PATH" ]] || VERIFY_PATH="/health"
    else
        STATIC_ROOT="${STATIC_ROOT%/}"
        [[ "$STATIC_ROOT" = /* ]] || die "--static-root must be an absolute path, got '$STATIC_ROOT'"
        [[ -n "$VERIFY_PATH" ]] || VERIFY_PATH="/"
    fi
fi

if [[ $DRY_RUN -eq 0 && "$(id -u)" -ne 0 ]]; then
    die "must run as root (sudo) — it writes /etc/nginx and runs certbot"
fi

VHOST="/etc/nginx/sites-available/${FQDN}.conf"
ENABLED="/etc/nginx/sites-enabled/${FQDN}.conf"

run() {
    if [[ $DRY_RUN -eq 1 ]]; then
        echo "  would run: $*"
    else
        "$@"
    fi
}

command -v nginx >/dev/null || die "nginx is not installed"
command -v certbot >/dev/null || die "certbot is not installed (apt install certbot python3-certbot-nginx)"

# ---------------------------------------------------------------------------
# 0. Removal — for a name that was provisioned and should no longer be served.
#
# A vhost outliving its DNS record is not harmless: the name may now point at
# somebody else's host, and the certificate keeps auto-renewing for a domain
# this server no longer owns. Renewal then starts failing, and a renewal failure
# is a signal you want to stay meaningful.
# ---------------------------------------------------------------------------
if [[ $REMOVE -eq 1 ]]; then
    log "Removing vhost and certificate for ${FQDN}"
    if [[ ! -f "$VHOST" && ! -d "/etc/letsencrypt/live/${FQDN}" ]]; then
        log "  nothing to remove — no vhost and no certificate for ${FQDN}"
        exit 0
    fi
    [[ -L "$ENABLED" || -f "$ENABLED" ]] && run rm -f "$ENABLED"
    [[ -f "$VHOST" ]] && run rm -f "$VHOST"
    if [[ -d "/etc/letsencrypt/live/${FQDN}" ]]; then
        run certbot delete --cert-name "$FQDN" --non-interactive
    fi
    run nginx -t
    run systemctl reload nginx
    if [[ $DRY_RUN -eq 0 ]]; then
        log "OK — ${FQDN} is no longer served by this host"
    else
        log "dry run complete — nothing was changed"
    fi
    exit 0
fi

# ---------------------------------------------------------------------------
# 1. Preconditions — fail here with a name, not three steps later with a symptom
# ---------------------------------------------------------------------------
if [[ -n "$STATIC_ROOT" ]]; then
    log "Checking preconditions for ${FQDN} -> static ${STATIC_ROOT}"

    # A missing root is a 404 on every request, and a missing index is a 403 on
    # "/" only — two different symptoms for the same class of mistake, both of
    # which read as an nginx problem rather than a missing file.
    if [[ ! -d "$STATIC_ROOT" ]]; then
        if [[ $DRY_RUN -eq 1 ]]; then
            log "  WARNING: ${STATIC_ROOT} does not exist yet (fine for --dry-run; a real run would refuse)"
        else
            die "--static-root ${STATIC_ROOT} does not exist — publish the files first"
        fi
    elif [[ ! -f "${STATIC_ROOT}/${INDEX_FILE}" ]]; then
        if [[ $DRY_RUN -eq 1 ]]; then
            log "  WARNING: ${STATIC_ROOT}/${INDEX_FILE} is missing (fine for --dry-run)"
        else
            die "${STATIC_ROOT}/${INDEX_FILE} is missing — nginx would answer 403 on / and it would look like a permission bug"
        fi
    else
        log "  static root ${STATIC_ROOT}: present, index ${INDEX_FILE} found"
    fi
else
    log "Checking preconditions for ${FQDN} -> 127.0.0.1:${UPSTREAM_PORT}"

    # The upstream must actually be listening. A vhost in front of nothing yields a
    # 502 that looks like a proxy misconfiguration, and you debug the wrong layer.
    if ! ss -ltn 2>/dev/null | grep -qE "[:.]${UPSTREAM_PORT}[[:space:]]"; then
        if [[ $DRY_RUN -eq 1 ]]; then
            # A dry run exists to be read BEFORE the service is up. Refusing to
            # plan until the thing already runs defeats the point of planning.
            log "  WARNING: nothing is listening on ${UPSTREAM_PORT} yet (fine for --dry-run; a real run would refuse)"
        else
            die "nothing is listening on port ${UPSTREAM_PORT} — start the service first, or you will provision a vhost in front of a 502"
        fi
    else
        log "  upstream port ${UPSTREAM_PORT}: listening"
    fi
fi

# DNS must resolve to this host, otherwise the HTTP-01 challenge cannot succeed
# and certbot burns a rate-limit slot proving it.
RESOLVED="$(getent hosts "$FQDN" | awk '{print $1}' | head -1 || true)"
MYIP="$(curl -s -m 10 https://api.ipify.org || true)"
if [[ -z "$RESOLVED" ]]; then
    if [[ $DRY_RUN -eq 1 ]]; then
        log "  WARNING: DNS does not resolve ${FQDN} yet (fine for --dry-run)"
    else
        die "DNS does not resolve ${FQDN} yet — add the A record and wait for propagation"
    fi
else
    log "  DNS ${FQDN} -> ${RESOLVED}   (this host: ${MYIP:-unknown})"
fi
if [[ -n "$MYIP" && -n "$RESOLVED" && "$RESOLVED" != "$MYIP" ]]; then
    if [[ $DRY_RUN -eq 1 ]]; then
        # Worth showing rather than hiding: a dry run on the WRONG host is the
        # most likely reason someone reads this output at all.
        log "  WARNING: ${FQDN} resolves to ${RESOLVED}, not to this host (${MYIP}) — a real run here would refuse; run it on ${RESOLVED}"
    else
    die "${FQDN} resolves to ${RESOLVED}, not to this host (${MYIP}) — the HTTP-01 challenge would fail"
    fi
fi

# ---------------------------------------------------------------------------
# 2. The vhost — plain HTTP first. certbot --nginx rewrites it for TLS and adds
#    the redirect, which is why we do not hand-write the 443 block here.
# ---------------------------------------------------------------------------
# Extra location blocks, assembled before the heredoc so the template below
# stays readable. nginx picks the most specific match, and `location = /path`
# (exact) beats `location /` — so these win without any ordering tricks.
#
# ONE body, built once and used by every location block below. It used to exist
# twice — once here for --public-path, once inline in the template — and two
# copies of the same block are exactly the pair that drifts.
if [[ -n "$STATIC_ROOT" ]]; then
    TARGET_DESC="static ${STATIC_ROOT}"
    MAIN_BODY=$(cat <<'STATICBODY'
        root __ROOT__;
        index __INDEX__;

        # =404 rather than falling back to the index: a typo in a path should
        # say "not here", not silently serve the front page and look like a
        # routing bug in whatever the page loads next.
        try_files $uri $uri/ =404;

        # Republished in place, so a cached copy is a wrong copy. The files are
        # small; revalidating every time costs a round trip and buys correctness.
        add_header Cache-Control "no-cache";
STATICBODY
)
    MAIN_BODY="${MAIN_BODY//__ROOT__/${STATIC_ROOT}}"
    MAIN_BODY="${MAIN_BODY//__INDEX__/${INDEX_FILE}}"
else
    TARGET_DESC="127.0.0.1:${UPSTREAM_PORT}"
    MAIN_BODY=$(cat <<'PROXYBODY'
        proxy_pass http://127.0.0.1:__PORT__;
        proxy_http_version 1.1;

        proxy_set_header Host              $host;
        proxy_set_header X-Real-IP         $remote_addr;
        proxy_set_header X-Forwarded-For   $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;

        # WebSocket upgrade passthrough — harmless for plain HTTP services,
        # and its absence is a silent breakage for the ones that need it.
        proxy_set_header Upgrade    $http_upgrade;
        proxy_set_header Connection $connection_upgrade;

        proxy_read_timeout 120s;
        proxy_send_timeout 120s;
PROXYBODY
)
    MAIN_BODY="${MAIN_BODY//__PORT__/${UPSTREAM_PORT}}"
    if [[ $STREAM -eq 1 ]]; then
        # Large bodies go straight through: with buffering on, nginx spools a big
        # upload to a temp file before the app sees a byte, and caps a buffered
        # download at proxy_max_temp_file_size. The longer timeouts cover a slow
        # client between reads, not the total transfer time.
        MAIN_BODY="${MAIN_BODY//proxy_read_timeout 120s;/proxy_read_timeout 600s;}"
        MAIN_BODY="${MAIN_BODY//proxy_send_timeout 120s;/proxy_send_timeout 600s;}"
        MAIN_BODY+=$'\n'"        proxy_request_buffering off;"$'\n'"        proxy_buffering off;"
    fi
fi
if [[ $STREAM -eq 1 && -n "$STATIC_ROOT" ]]; then
    die "--stream only applies to --upstream-port (a static root has no upstream to stream to)"
fi

EXTRA_LOCATIONS=""
for _p in ${DENY_PATHS+"${DENY_PATHS[@]}"}; do
    # 404 rather than 403: an absent route tells a scanner less than a
    # forbidden one, and this path is meant to look like it does not exist.
    EXTRA_LOCATIONS+="    location = ${_p} { return 404; }"$'\n'
done
for _p in ${PUBLIC_PATHS+"${PUBLIC_PATHS[@]}"}; do
    EXTRA_LOCATIONS+="    location = ${_p} {"$'\n'"${MAIN_BODY}"$'\n'"    }"$'\n'
done

AUTH_BLOCK=""
if [[ -n "$BASIC_AUTH_FILE" ]]; then
    if [[ ! -f "$BASIC_AUTH_FILE" ]]; then
        # Same rule as every other precondition here: a dry run is meant to be
        # readable BEFORE the pieces exist, a real run is not.
        if [[ $DRY_RUN -eq 1 ]]; then
            log "  WARNING: --basic-auth file ${BASIC_AUTH_FILE} does not exist yet (fine for --dry-run)"
        else
            die "--basic-auth file not found: ${BASIC_AUTH_FILE} (create it with: htpasswd -c ${BASIC_AUTH_FILE} <user>)"
        fi
    fi
    AUTH_BLOCK="        auth_basic           \"${FQDN}\";"$'\n'"        auth_basic_user_file ${BASIC_AUTH_FILE};"$'\n'
fi

render_vhost() {
    cat <<NGINX
# Managed by fleettools/scripts/provision-nginx-vhost.sh
# Service: ${FQDN}  ->  ${TARGET_DESC}
server {
    listen 80;
    listen [::]:80;
    server_name ${FQDN};

    access_log /var/log/nginx/${FQDN}.access.log;
    error_log  /var/log/nginx/${FQDN}.error.log;

    client_max_body_size ${MAX_BODY};

${EXTRA_LOCATIONS}    location / {
${AUTH_BLOCK}${MAIN_BODY}
    }
}
NGINX
}

log "Writing ${VHOST}"
# ONE template, rendered either to stdout (dry run) or to the file. Two copies
# of a config template is exactly the pair that drifts, and the copy that drifts
# is the one nobody reads — the dry run.
if [[ $DRY_RUN -eq 1 ]]; then
    echo "  would write ${VHOST}:"
    echo "  ---8<---"
    render_vhost | sed 's/^/  /'
    echo "  --->8---"
else
    render_vhost > "$VHOST"
fi

# $connection_upgrade needs a map, defined once for the whole server.
MAPFILE="/etc/nginx/conf.d/websocket_upgrade.conf"
if [[ ! -f "$MAPFILE" ]]; then
    log "Adding shared websocket upgrade map (${MAPFILE})"
    if [[ $DRY_RUN -eq 1 ]]; then
        echo "  would create ${MAPFILE}"
    else
        cat > "$MAPFILE" <<'MAP'
# Managed by fleettools/scripts/provision-nginx-vhost.sh
map $http_upgrade $connection_upgrade {
    default upgrade;
    ''      close;
}
MAP
    fi
else
    log "  websocket upgrade map already present"
fi

log "Enabling vhost"
run ln -sfn "$VHOST" "$ENABLED"

log "Testing nginx config"
run nginx -t
log "Reloading nginx"
run systemctl reload nginx

# ---------------------------------------------------------------------------
# 3. TLS
# ---------------------------------------------------------------------------
if [[ -d "/etc/letsencrypt/live/${FQDN}" ]]; then
    log "Certificate for ${FQDN} already exists — reusing it (not reissuing)"
    run certbot --nginx -d "$FQDN" --reinstall --redirect --non-interactive --agree-tos
else
    log "Requesting Let's Encrypt certificate for ${FQDN}"
    CERTBOT_EMAIL_ARGS=(--register-unsafely-without-email)
    [[ -n "$EMAIL" ]] && CERTBOT_EMAIL_ARGS=(--email "$EMAIL")
    run certbot --nginx -d "$FQDN" --redirect --non-interactive --agree-tos "${CERTBOT_EMAIL_ARGS[@]}"
fi

run nginx -t
run systemctl reload nginx

# ---------------------------------------------------------------------------
# 4. Verify — the run is not "done" because the commands exited 0. Measure it.
# ---------------------------------------------------------------------------
if [[ $DRY_RUN -eq 1 ]]; then
    log "dry run complete — nothing was changed"
    exit 0
fi

log "Verifying"
sleep 2

# What counts as success depends on what we just built. With basic auth in front
# of the path we probe, a 401 IS the passing answer: it proves nginx is serving
# this name AND that the credential gate is live. Treating 200 as the only
# success would fail a correct run; treating any 2xx/4xx as success would let a
# vhost with the auth block silently missing pass as fine.
EXPECT="200"
EXPECT_WHY="the service answers"
if [[ -n "$BASIC_AUTH_FILE" ]]; then
    IS_PUBLIC=0
    for _p in ${PUBLIC_PATHS+"${PUBLIC_PATHS[@]}"}; do
        [[ "$_p" == "$VERIFY_PATH" ]] && IS_PUBLIC=1
    done
    if [[ $IS_PUBLIC -eq 0 ]]; then
        EXPECT="401"
        EXPECT_WHY="basic auth is in force"
    fi
fi

HTTPS_CODE="$(curl -s -o /dev/null -w '%{http_code}' -m 15 "https://${FQDN}${VERIFY_PATH}" || echo 000)"
REDIR_CODE="$(curl -s -o /dev/null -w '%{http_code}' -m 15 "http://${FQDN}${VERIFY_PATH}" || echo 000)"
CERT_EXP="$(openssl x509 -enddate -noout -in "/etc/letsencrypt/live/${FQDN}/fullchain.pem" 2>/dev/null | cut -d= -f2 || echo unknown)"

echo
echo "  https://${FQDN}${VERIFY_PATH}  -> ${HTTPS_CODE}   (expected ${EXPECT}: ${EXPECT_WHY})"
echo "  http://${FQDN}${VERIFY_PATH}   -> ${REDIR_CODE}  (301/308 = redirect to TLS is in place)"
echo "  certificate expires     -> ${CERT_EXP}"
echo

if [[ "$HTTPS_CODE" == "$EXPECT" ]]; then
    log "OK — ${FQDN} is served over TLS"
else
    if [[ "$EXPECT" == "401" && "$HTTPS_CODE" == "200" ]]; then
        die "https://${FQDN}${VERIFY_PATH} returned 200 but basic auth was requested — the content is being served WITHOUT a credential. Do not leave it up; re-check the auth_basic block in ${VHOST}"
    fi
    die "https://${FQDN}${VERIFY_PATH} returned ${HTTPS_CODE}, expected ${EXPECT}. The vhost is in place but the target is not answering through it; check /var/log/nginx/${FQDN}.error.log"
fi

if [[ -n "$BASIC_AUTH_FILE" ]]; then
    cat <<REMINDER

Basic auth is on, which stops a passer-by, not an attacker. Two things it does
NOT do, and both are easy to assume it does:

  1. It does not encrypt anything on its own — the credential rides in a header,
     reversibly encoded. TLS is what protects it, so never serve this name over
     plain HTTP (the redirect above is part of the protection, not a nicety).
  2. It does not rate-limit guesses. Use a password long enough that guessing is
     not the cheap attack, and do not reuse one from anywhere else.

REMINDER
elif [[ -n "$STATIC_ROOT" ]]; then
    cat <<REMINDER

NEXT, and do not skip it: this name serves ${STATIC_ROOT} to anyone who asks.
If that was not the intent, re-run with --basic-auth <htpasswd-file>. A page
being unlisted is not the same as it being private — a certificate for this
name is published to the public Certificate Transparency logs the moment it is
issued, so the hostname is discoverable whether or not you ever share it.

REMINDER
else
    cat <<REMINDER

NEXT, and do not skip it: nginx does not authenticate anything. Until the app
itself requires a token, this domain is an open front door with a nicer name
than the raw IP:port it replaced. Two follow-ups belong with this change:

  1. app-level auth on the service
  2. bind the container to 127.0.0.1 so the raw port stops being reachable
     from outside (nginx reaches it over loopback either way)

REMINDER
fi
