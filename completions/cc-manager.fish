# Print an optspec for argparse to handle cmd's options that are independent of any subcommand.
function __fish_cc_manager_global_optspecs
    string join \n config= h/help V/version
end

function __fish_cc_manager_needs_command
    # Figure out if the current invocation already has a command.
    set -l cmd (commandline -opc)
    set -e cmd[1]
    argparse -s (__fish_cc_manager_global_optspecs) -- $cmd 2>/dev/null
    or return
    if set -q argv[1]
        # Also print the command, so this can be used to figure out what it is.
        echo $argv[1]
        return 1
    end
    return 0
end

function __fish_cc_manager_using_subcommand
    set -l cmd (__fish_cc_manager_needs_command)
    test -z "$cmd"
    and return 1
    contains -- $cmd[1] $argv
end

complete -c cc-manager -n "__fish_cc_manager_needs_command" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_needs_command" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -s V -l version -d 'Print version'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "list" -d 'List the running sessions'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "ls" -d 'List the running sessions'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "new" -d 'Start a session in a directory or a known project'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "attach" -d 'Open a session in this terminal'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "a" -d 'Open a session in this terminal'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "close" -d 'Close a session; its conversation stays on disk'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "take-over" -d 'Move a session from another terminal here: it is ended there and resumed here'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "send" -d 'Type a prompt into a session'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "rename" -d 'Name the tab of a session; Claude Code\'s own name for it stays'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "move" -d 'Move the tab of a session'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "defaults" -d 'Show or set the model and effort of new sessions'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "keys" -d 'List the keys of the dashboard and of a session'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "watch" -d 'Watch the sessions in the background and send the notifications'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "restart" -d 'Start the program of a failed session again'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "peek" -d 'Print the screen of a session'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "manager" -d 'Show the manager session, make a session the manager, or set one up'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "usage" -d 'Show the usage limits of the account'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "restore" -d 'Start the sessions again that ended without you: in a crash, a restart, a power cut'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "guide" -d 'Print how an agent runs the sessions with cc-manager; the manager session is told this'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "hook" -d 'Called by Claude Code in the manager session'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "status-line" -d 'Print the session tabs for the tmux status bar'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "completions" -d 'Print a shell completion script'
complete -c cc-manager -n "__fish_cc_manager_needs_command" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand list" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand list" -l json -d 'Print JSON'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand list" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand ls" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand ls" -l json -d 'Print JSON'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand ls" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s n -l name -d 'Name of the session' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s r -l resume -d 'Resume a conversation by id; without an id Claude Code shows its picker' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s m -l model -d 'Model of the session' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s e -l effort -d 'Effort of the session' -r -f -a "low\t''
medium\t''
high\t''
xhigh\t''
max\t''"
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s c -l continue -d 'Continue the latest conversation of the directory. This is what happens anyway when the directory has one'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s f -l fresh -d 'Start a new conversation even when the directory has one'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s a -l attach -d 'Open the session after starting it'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -l manager -d 'Make the session the manager'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand new" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand attach" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand attach" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand a" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand a" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand close" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand close" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand take-over" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand take-over" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand send" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand send" -l no-enter -d 'Type the text but do not submit it'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand send" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand rename" -l socket -d 'The tmux server `session` is a session of (the keys of the bar use this)' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand rename" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand rename" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand move" -l socket -d 'The tmux server `session` is a session of (the keys of the bar use this)' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand move" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand move" -l bar -d 'Both are places in the bar: a tab was dropped on another'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand move" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand defaults" -s m -l model -d 'The model, or `none` for Claude Code\'s own choice' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand defaults" -s e -l effort -d 'The effort, or `none` for Claude Code\'s own choice' -r -f -a "none\t''
low\t''
medium\t''
high\t''
xhigh\t''
max\t''"
complete -c cc-manager -n "__fish_cc_manager_using_subcommand defaults" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand defaults" -l reset -d 'Take both from the configuration file again'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand defaults" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand keys" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand keys" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand watch" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand watch" -s v -l verbose -d 'Print every notification and why one was not sent'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand watch" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restart" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restart" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand peek" -s l -l lines -d 'Number of lines from the bottom of the screen' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand peek" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand peek" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -l clear -d 'No session is the manager'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "setup" -d 'Create the manager session, or change how it starts'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "start" -d 'Start the manager session when it is not running'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "stop" -d 'Close the manager session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "run" -d 'Start the manager session and stay until it ends: what the service runs'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "service" -d 'The service that starts the manager session at login (systemd, on macOS launchd)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and not __fish_seen_subcommand_from setup start stop run service help" -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -s n -l name -d 'Its name: of the tab, in Claude Code and in Remote Control' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -s d -l dir -d 'Its directory; it is made when it is not there' -r -f -a "(__fish_complete_directories)"
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -s m -l mode -d 'Its permission mode; `default` is the one Claude Code is set to' -r -f -a "default\t''
manual\t''
accept-edits\t''
plan\t''
auto\t''
bypass\t''"
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -l remote-control -d 'Start it with Remote Control (the default) or without' -r -f -a "true\t''
false\t''"
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -l service -d 'Start it at login with a service (systemd user service, on macOS a launchd agent)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -l no-start -d 'Do not start it now'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from setup" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from start" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from start" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from stop" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from stop" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from run" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from run" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from service" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from service" -s h -l help -d 'Print help (see more with \'--help\')'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "setup" -d 'Create the manager session, or change how it starts'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "start" -d 'Start the manager session when it is not running'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "stop" -d 'Close the manager session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "run" -d 'Start the manager session and stay until it ends: what the service runs'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "service" -d 'The service that starts the manager session at login (systemd, on macOS launchd)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand manager; and __fish_seen_subcommand_from help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand usage" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand usage" -l json -d 'Print JSON'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand usage" -l refresh -d 'Ask the server now instead of using recent numbers'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand usage" -l tmux -d 'Format for the tmux status bar'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand usage" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restore" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restore" -l list -d 'Only list them'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restore" -l forget -d 'Forget them; their conversations stay on disk'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand restore" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand guide" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand guide" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand hook" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand hook" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l socket -d 'Socket of the tmux server the bar belongs to' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l current -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l width -d 'Width of the terminal; the tabs are fitted to it' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l drag -d 'While a tab is dragged in the bar: its number, and the number of the tab it is over' -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l drop -r
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand status-line" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand completions" -l config -d 'Configuration file' -r -F
complete -c cc-manager -n "__fish_cc_manager_using_subcommand completions" -s h -l help -d 'Print help'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "list" -d 'List the running sessions'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "new" -d 'Start a session in a directory or a known project'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "attach" -d 'Open a session in this terminal'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "close" -d 'Close a session; its conversation stays on disk'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "take-over" -d 'Move a session from another terminal here: it is ended there and resumed here'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "send" -d 'Type a prompt into a session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "rename" -d 'Name the tab of a session; Claude Code\'s own name for it stays'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "move" -d 'Move the tab of a session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "defaults" -d 'Show or set the model and effort of new sessions'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "keys" -d 'List the keys of the dashboard and of a session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "watch" -d 'Watch the sessions in the background and send the notifications'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "restart" -d 'Start the program of a failed session again'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "peek" -d 'Print the screen of a session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "manager" -d 'Show the manager session, make a session the manager, or set one up'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "usage" -d 'Show the usage limits of the account'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "restore" -d 'Start the sessions again that ended without you: in a crash, a restart, a power cut'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "guide" -d 'Print how an agent runs the sessions with cc-manager; the manager session is told this'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "hook" -d 'Called by Claude Code in the manager session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "status-line" -d 'Print the session tabs for the tmux status bar'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "completions" -d 'Print a shell completion script'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and not __fish_seen_subcommand_from list new attach close take-over send rename move defaults keys watch restart peek manager usage restore guide hook status-line completions help" -f -a "help" -d 'Print this message or the help of the given subcommand(s)'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and __fish_seen_subcommand_from manager" -f -a "setup" -d 'Create the manager session, or change how it starts'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and __fish_seen_subcommand_from manager" -f -a "start" -d 'Start the manager session when it is not running'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and __fish_seen_subcommand_from manager" -f -a "stop" -d 'Close the manager session'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and __fish_seen_subcommand_from manager" -f -a "run" -d 'Start the manager session and stay until it ends: what the service runs'
complete -c cc-manager -n "__fish_cc_manager_using_subcommand help; and __fish_seen_subcommand_from manager" -f -a "service" -d 'The service that starts the manager session at login (systemd, on macOS launchd)'
