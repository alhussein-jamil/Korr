#compdef korr

_korr_commands() {
  local -a commands
  commands=(
    'new:Create a new Korr project'
    'init:Initialize a Korr project in the current directory'
    'add:Add or update a dependency in korr.toml'
    'remove:Remove a dependency from korr.toml'
    'completions:Print shell completions'
    'check:Typecheck and print compact JSON diagnostics'
    'bindgen:Generate Rust FFI bindings'
    'import-rust:Convert supported Rust source to Korr'
    'test:Run @test functions, using JIT when supported'
    'run:Build and execute a Korr program'
    'build:Compile a binary'
    'fmt:Format .kr files in place or verify formatting'
    'doc:Generate Markdown API documentation'
    'repl:Start an interactive Korr REPL'
    'clean:Remove cached build artifacts'
    'doctor:Verify korr, Rust toolchain, cache, and editor setup'
    'lsp:Start the stdio Language Server Protocol server'
  )
  _describe -t commands 'korr command' commands
}

_korr() {
  local curcontext="$curcontext" state line
  typeset -A opt_args

  _arguments -C \
    '--spec[Print the language card]' \
    '(-V --version)'{-V,--version}'[Print version]' \
    '(-h --help)'{-h,--help}'[Print help]' \
    '1: :->cmds' \
    '*::arg:->args'

  case "$state" in
    cmds)
      _korr_commands
      ;;
    args)
      case "$line[1]" in
        completions)
          _values 'shell' \
            'bash[Print Bash shell completions]' \
            'zsh[Print Zsh shell completions]' \
            'fish[Print Fish shell completions]'
          ;;
        run|build)
          _arguments \
            '--release[Build with LLVM/LTO release optimizations]' \
            '*:path:_files'
          ;;
        fmt)
          _arguments \
            '--check[Verify formatting without modifying files]' \
            '*:path:_files'
          ;;
        add)
          _arguments \
            '--path[Path to a local crate dependency]:dir:_files -/' \
            '(-v --version)'{-v,--version}'[Crate version requirement]:version:' \
            '(-F --features)'{-F,--features}'[Comma-separated crate features]:features:' \
            '(-h --help)'{-h,--help}'[Print help]' \
            '1:crate:'
          ;;
        remove)
          _arguments \
            '(-h --help)'{-h,--help}'[Print help]' \
            '1:crate:'
          ;;
        new)
          _arguments '1:project name:'
          ;;
        import-rust)
          _arguments '--json[Print JSON diagnostics on stderr]' '*:path:_files'
          ;;
        test)
          _arguments \
            '--jit-only[Fail if tests require native compilation]' \
            '(-w --watch)'{-w,--watch}'[Rerun tests on changes]' \
            '1:path:_files' \
            '2:test name:'
          ;;
        check|doc|clean|bindgen)
          _arguments '*:path:_files'
          ;;
        init|repl|doctor|lsp)
          ;;
      esac
      ;;
  esac
}

_korr "$@"
