_korr_complete() {
  local current command
  current=${COMP_WORDS[COMP_CWORD]}
  COMPREPLY=()

  if (( COMP_CWORD == 1 )); then
    COMPREPLY=($(compgen -W "new init add remove check bindgen import-rust test run build fmt doc repl clean doctor lsp completions --spec --version -V --help -h" -- "$current"))
    return
  fi

  command=${COMP_WORDS[1]}
  if [[ $command == "completions" && COMP_CWORD -eq 2 ]]; then
    COMPREPLY=($(compgen -W "bash zsh fish" -- "$current"))
    return
  fi

  if [[ $current == -* ]]; then
    case $command in
      run|build)
        COMPREPLY=($(compgen -W "--release" -- "$current"))
        ;;
      import-rust)
        COMPREPLY=($(compgen -W "--json --help" -- "$current"))
        ;;
      test)
        COMPREPLY=($(compgen -W "--jit-only --watch -w --help" -- "$current"))
        ;;
      fmt)
        COMPREPLY=($(compgen -W "--check" -- "$current"))
        ;;
      add)
        COMPREPLY=($(compgen -W "--path --version --features" -- "$current"))
        ;;
    esac
  fi
}

complete -o default -F _korr_complete korr
