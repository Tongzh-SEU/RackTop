# Network capacity workers are independent of the snapshot SSH channel.
# FD 9 is inherited by timeout AND df. Never unlock/remove/replace that inode:
# if df survives SIGKILL in uninterruptible sleep, later refreshes stay excluded.
racktop_network_capacity() {
  command -v flock >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1 &&
    command -v sha256sum >/dev/null 2>&1 && command -v nohup >/dev/null 2>&1 || return 0
  state=$(racktop_disk_state_dir) || return 0
  namespace=$(readlink /proc/self/ns/mnt) || return 0
  worker='
    entry=$1; mount=$2
    if rows=$(timeout -k 1 3 df -k --output=size,used,avail -- "$mount" 2>/dev/null); then
      values=$(printf "%s\n" "$rows" | awk "NR == 2 && NF == 3 && \$1 ~ /^[0-9]+$/ && \$2 ~ /^[0-9]+$/ && \$3 ~ /^[0-9]+$/ && \$1 > 0 && \$2 <= \$1 && \$3 <= \$1 { print \$2 \"|\" \$1 \"|\" \$3 }")
      if [ -n "$values" ]; then
        printf "%s|%s\n" "$values" "$(date +%s)" > "$entry/result.new" && mv -f -- "$entry/result.new" "$entry/result"
        printf "success\n" > "$entry/outcome"
        exit 0
      fi
    fi
    printf "failed\n" > "$entry/outcome"
  '
  # mountinfo has escaped paths; keep whole records for remount/cache identity.
  awk '
    { for(i=7;i<NF;i++) if($i=="-") {
        type=$(i+1)
        if(type ~ /^(nfs|nfs4|cifs|smb3|smbfs|ceph|glusterfs|lustre|afs|9p|fuse\..+)$/) print
        break
    }}
  ' "${RACKTOP_MOUNTINFO:-/proc/self/mountinfo}" | head -n 16 | while IFS= read -r record; do
    encoded=$(printf '%s\n' "$record" | awk '{print $5}')
    case "$encoded" in *'\012'*|*'\015'*|*'|'*) continue ;; esac
    mount=$(printf '%b' "$encoded")
    case "$mount" in /sys|/sys/*|/proc|/proc/*|/dev|/dev/*|/run|/run/*|/boot/efi|/boot/efi/*|/snap/*|/var/lib/docker/*|/var/lib/containers/*|/var/lib/kubelet/*) continue ;; esac
    key=$(printf '%s\n%s\n' "$namespace" "$record" | sha256sum); key=${key%% *}
    entry=$state/$key
    (umask 077; mkdir -m 700 -- "$entry") 2>/dev/null || :
    [ ! -L "$entry" ] && [ -d "$entry" ] || continue
    now=$(date +%s)
    if [ -f "$entry/result" ]; then
      IFS='|' read -r used total available collected < "$entry/result"
      case "$collected" in ''|*[!0-9]*) continue ;; esac
      stale=0
      [ "$now" -ge "$collected" ] && [ "$((now - collected))" -le 60 ] && [ "$(cat "$entry/outcome" 2>/dev/null)" = success ] || stale=1
      printf '%s|%s|%s|%s||%s|%s\n' "$mount" "$used" "$total" "$available" "$collected" "$stale"
    fi
    (
      umask 077
      flock -n 9 || exit 0
      last=0
      [ ! -f "$entry/attempt" ] || read -r last < "$entry/attempt"
      case "$last" in ''|*[!0-9]*) last=0 ;; esac
      # Bound retries across refreshes, processes and clients of the same UID.
      [ "$now" -lt "$last" ] || [ "$((now - last))" -ge 30 ] || exit 0
      printf '%s\n' "$now" > "$entry/attempt"
      nohup sh -c "$worker" racktop-capacity "$entry" "$mount" </dev/null >/dev/null 2>&1 &
    ) 9>>"$entry/lock"
  done
}
