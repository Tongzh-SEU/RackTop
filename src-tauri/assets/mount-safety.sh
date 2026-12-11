# Read kernel mount metadata only; never probe a mount to discover its type.
racktop_local_path() {
  case "$1" in /*) ;; *) return 1 ;; esac
  RACKTOP_CHECK_PATH=$1 RACKTOP_CHECK_TREE=${2:-0} awk '
    function decode(s) {
      gsub(/\\040/, " ", s); gsub(/\\011/, "\t", s); gsub(/\\134/, "\\", s); return s
    }
    function beneath(path, mount) { return mount == "/" || path == mount || index(path, mount "/") == 1 }
    function localfs(type) { return type ~ /^(ext[234]|xfs|btrfs|zfs|tmpfs|ramfs|rootfs|overlay|squashfs|vfat|exfat|ntfs3)$/ }
    BEGIN {
      path=ENVIRON["RACKTOP_CHECK_PATH"]
      # Refuse ambiguous spellings rather than resolving through a filesystem.
      if (path ~ /(^|\/)\.\.?($|\/)/ || path ~ /\/\// || path ~ /[\n\r|]/) exit 1
      sub(/\/$/, "", path); if (path == "") path="/"
    }
    {
      mount=decode($5); type=""
      for (i=7; i<NF; i++) if ($i == "-") { type=$(i+1); break }
      if (beneath(path, mount) && length(mount) >= longest) { longest=length(mount); safe=localfs(type) }
      # Recursive usage can still stat a nested mount; do not walk a tree containing one.
      if (ENVIRON["RACKTOP_CHECK_TREE"] == "1" && beneath(mount, path) && !localfs(type)) nested=1
    }
    END { exit !(longest && safe && !nested) }
  ' "${RACKTOP_MOUNTINFO:-/proc/self/mountinfo}" || return 1
  # Check each component before following it. A local symlink may lead to NFS.
  rest=${1#/}; prefix=
  while [ -n "$rest" ]; do
    part=${rest%%/*}; prefix=$prefix/$part
    [ ! -L "$prefix" ] || return 1
    case "$rest" in */*) rest=${rest#*/} ;; *) break ;; esac
  done
}

# Keep scan locks off HOME: it may itself be an unavailable network mount.
racktop_disk_state_dir() {
  racktop_local_path /tmp || return 1
  uid=$(id -u) || return 1
  state=/tmp/racktop-disks-$uid
  (umask 077; mkdir -m 700 -- "$state") 2>/dev/null || :
  [ ! -L "$state" ] && [ -d "$state" ] || return 1
  [ "$(stat -c '%u:%a' -- "$state" 2>/dev/null)" = "$uid:700" ] || return 1
  printf '%s\n' "$state"
}
