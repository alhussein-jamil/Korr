# Fish shell completions for korr

complete -c korr -n '__fish_use_subcommand' -l spec -d 'Print the language card'
complete -c korr -n '__fish_use_subcommand' -s V -l version -d 'Print version'
complete -c korr -n '__fish_use_subcommand' -s h -l help -d 'Print help'

complete -c korr -n '__fish_use_subcommand' -f -a 'new' -d 'Create a new Korr project'
complete -c korr -n '__fish_use_subcommand' -f -a 'init' -d 'Initialize a Korr project in the current directory'
complete -c korr -n '__fish_use_subcommand' -f -a 'add' -d 'Add or update a dependency in korr.toml'
complete -c korr -n '__fish_use_subcommand' -f -a 'remove' -d 'Remove a dependency from korr.toml'
complete -c korr -n '__fish_use_subcommand' -f -a 'completions' -d 'Print shell completions'
complete -c korr -n '__fish_use_subcommand' -f -a 'check' -d 'Typecheck and print compact JSON diagnostics'
complete -c korr -n '__fish_use_subcommand' -f -a 'test' -d 'Run @test functions via Tier 1 Cranelift JIT'
complete -c korr -n '__fish_use_subcommand' -f -a 'run' -d 'Build and execute a Korr program'
complete -c korr -n '__fish_use_subcommand' -f -a 'build' -d 'Compile a binary'
complete -c korr -n '__fish_use_subcommand' -f -a 'fmt' -d 'Format .kr files in place or verify formatting'
complete -c korr -n '__fish_use_subcommand' -f -a 'doc' -d 'Generate Markdown API documentation'
complete -c korr -n '__fish_use_subcommand' -f -a 'repl' -d 'Start an interactive Korr REPL'
complete -c korr -n '__fish_use_subcommand' -f -a 'clean' -d 'Remove cached build artifacts'
complete -c korr -n '__fish_use_subcommand' -f -a 'doctor' -d 'Verify korr, Rust toolchain, cache, and editor setup'
complete -c korr -n '__fish_use_subcommand' -f -a 'lsp' -d 'Start the stdio Language Server Protocol server'

complete -c korr -n '__fish_seen_subcommand_from completions' -f -a 'bash' -d 'Print Bash shell completions'
complete -c korr -n '__fish_seen_subcommand_from completions' -f -a 'zsh' -d 'Print Zsh shell completions'
complete -c korr -n '__fish_seen_subcommand_from completions' -f -a 'fish' -d 'Print Fish shell completions'

complete -c korr -n '__fish_seen_subcommand_from run build' -l release -d 'Build with LLVM/LTO release optimizations'
complete -c korr -n '__fish_seen_subcommand_from fmt' -l check -d 'Verify formatting without modifying files'

complete -c korr -n '__fish_seen_subcommand_from add' -l path -r -F -d 'Path to a local crate dependency'
complete -c korr -n '__fish_seen_subcommand_from add' -s v -l version -r -d 'Crate version requirement'
complete -c korr -n '__fish_seen_subcommand_from add' -s F -l features -r -d 'Comma-separated crate features'
complete -c korr -n '__fish_seen_subcommand_from add remove' -s h -l help -d 'Print help'
