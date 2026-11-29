# Sourced by the four-platform room scripts. Anyone who can comment on a commit can post
# a line that looks like ours, so only github-actions[bot]'s comments are read, and every
# field is checked before it reaches arithmetic, adb or the app.

# jq filter for `gh api .../comments --jq`: bodies of comments this workflow's token posted.
RENDEZVOUS_JQ='.[] | select(.user.login == "github-actions[bot]") | .body'

RV_ADVERTISE_RE='^[][A-Za-z0-9.:-]+:[0-9]{1,5}$'
# No leading zero: bash arithmetic would read it as octal.
RV_START_RE='^[1-9][0-9]{0,11}$'
RV_TOKEN_RE='^freespeak-invite:[A-Za-z0-9+/=_-]+$'
RV_PLATFORM_RE='^[a-z]{1,16}$'

# parse_rendezvous LINE: sets ADVERTISE, START_AT and TOKEN when all three are well formed;
# otherwise returns 1 and leaves them as they were.
parse_rendezvous() {
  local adv start tok
  adv="$(printf '%s\n' "$1" | sed -n 's/.*advertise=\([^ ]*\).*/\1/p')"
  start="$(printf '%s\n' "$1" | sed -n 's/.*start_at=\([^ ]*\).*/\1/p')"
  tok="$(printf '%s\n' "$1" | sed -n 's/.*token=\([^ ]*\).*/\1/p')"
  [[ "$adv" =~ $RV_ADVERTISE_RE && "$start" =~ $RV_START_RE && "$tok" =~ $RV_TOKEN_RE ]] || return 1
  ADVERTISE="$adv"
  START_AT="$start"
  TOKEN="$tok"
}

# valid_platform NAME: a done comment's platform is one lower-case word.
valid_platform() {
  [[ "$1" =~ $RV_PLATFORM_RE ]]
}
