# hook_env DIR: ebuild.sh sources the user's hook files shipped in DIR. The
# saved environment cannot set these names, so they are exported here.
hook_env() {
  export PORTAGE_BASHRC="$1/etc/portage/bashrc" PM_EBUILD_HOOK_DIR="$1/etc/portage/env"
  PORTAGE_BASHRC_FILES=$(ls -d "$1"/profile/* 2>/dev/null)
  export PORTAGE_BASHRC_FILES
}
