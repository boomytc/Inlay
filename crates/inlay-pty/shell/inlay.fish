# fish 的 shell 集成：在首次提示符前加载启动目录中的 Python 环境，报告命令块和当前目录。
# 使用 OSC 133 和 OSC 7，加载环境时可在用户提示符前添加环境名称。
# inlay 通过 `XDG_DATA_DIRS` 注册 `vendor_conf.d` 脚本，启动前按需生成本文件。

# 恢复原有的 `XDG_DATA_DIRS`，子进程不继承 inlay 的脚本目录。
if set -q INLAY_XDG_DATA_DIRS
    set -gx XDG_DATA_DIRS $INLAY_XDG_DATA_DIRS
    set -e INLAY_XDG_DATA_DIRS
else
    set -e XDG_DATA_DIRS
end
# 命令行报告附带的随机数，保存在未导出的变量中，供 OSC 133 验证。
set -g __inlay_nonce "$INLAY_NONCE"
set -l remote_open "$INLAY_REMOTE_OPEN"
set -e INLAY_NONCE INLAY_REMOTE_OPEN
# `INLAY_PYTHON=0` 时不加载启动目录中的 Python 环境：用户没有允许这个目录。
set -g __inlay_python "$INLAY_PYTHON"
# 用户为项目选择的环境的目录；为空时找启动目录中的环境。
set -g __inlay_python_env "$INLAY_PYTHON_ENV"
set -e INLAY_PYTHON INLAY_PYTHON_ENV

status is-interactive; or exit
set -q __inlay_hooked; and exit
set -g __inlay_hooked 1
# 记录启动目录，用户配置中的 `cd` 不改变项目环境的选择。
set -g __inlay_python_root "$PWD"
set -g __inlay_python_script (string replace -r '/fish/fish/vendor_conf.d/inlay.fish$' '/python.fish' -- (status filename))

# 解析路径依赖 fish 3.5 起提供的 `path`；更早的版本不定义 `inlay`。
if test "$remote_open" = 1; and test -n "$__inlay_nonce"; and builtin -q path
    # 读取正十进制数，去掉前导零，最大值为 u64::MAX。
    function __inlay_open_number
        string match -rq '^0*[1-9][0-9]*$' -- "$argv[1]"; or return 1
        set -l number (string replace -r '^0+' '' -- "$argv[1]")
        set -l length (string length -- "$number")
        test "$length" -le 20; or return 1
        # `test` 只比较 64 位有符号整数：20 位的数拆成前后各 10 位分别比较。
        if test "$length" -eq 20
            set -l high (string sub -l 10 -- "$number")
            set -l low (string sub -s 11 -- "$number")
            test "$high" -le 1844674407; or return 1
            if test "$high" -eq 1844674407
                test "$low" -le 3709551615; or return 1
            end
        end
        printf '%s\n' "$number"
    end

    # 解析路径和行列号，通过终端发送打开请求。
    function inlay
        if test (count $argv) -eq 0
            printf '%s\n' 'Usage: inlay <path[:line[:col]]> ...'
            return 0
        end
        set -l code 0
        set -l control '[\x00-\x1f\x7f-\x9f]'
        for arg in $argv
            # 控制字符会混入 OSC 序列；引号中的 `~` 未经 shell 展开，按主目录处理。
            if test -z "$arg"; or string match -rq "$control" -- "$arg"
                printf 'inlay: invalid path\n' >&2
                set code 1
                continue
            end
            set -l target "$arg"
            switch "$arg"
                case '~'
                    set target "$HOME"
                case '~/*'
                    set target "$HOME"(string sub -s 2 -- "$arg")
            end
            set -l line 0
            set -l col 0
            set -l kind file

            # 名称含 `:` 的现存路径按原名打开；否则把末尾的 `:行` 或 `:行:列` 解析为位置。
            if not test -e "$target"
                set -l parts (string split -r -m 1 : -- "$target")
                if test (count $parts) -eq 2; and test -n "$parts[1]"
                    set -l number (__inlay_open_number "$parts[2]")
                    if test -n "$number"
                        set target "$parts[1]"
                        set line "$number"
                        set parts (string split -r -m 1 : -- "$target")
                        if test (count $parts) -eq 2; and test -n "$parts[1]"
                            set number (__inlay_open_number "$parts[2]")
                            if test -n "$number"
                                set target "$parts[1]"
                                set col "$line"
                                set line "$number"
                            end
                        end
                    end
                end
            end
            if test -d "$target"
                set kind dir
                set line 0
                set col 0
            else if string match -q '*/' -- "$target"
                printf 'inlay: no such directory: %s\n' "$arg" >&2
                set code 1
                continue
            end

            # 符号链接解析后的路径同样不能含控制字符。
            set -l resolved (builtin path resolve -Z -- "$target" | string split0)
            if test -z "$resolved"; or string match -rq "$control" -- "$resolved"
                printf 'inlay: invalid path\n' >&2
                set code 1
                continue
            end

            # 写入 `/dev/tty`：标准输出被重定向时请求仍发给终端。
            printf '\e]777;inlay-open;nonce=%s;%s;%s;%s;%s\a' \
                "$__inlay_nonce" "$kind" "$line" "$col" (string escape --style=url -- "$resolved") >/dev/tty; or set code 1
        end
        return "$code"
    end
end

function __inlay_prompt --on-event fish_prompt
    if set -q __inlay_python_script
        set -l script "$__inlay_python_script"
        set -e __inlay_python_script
        test "$__inlay_python" = 0; or source "$script"
        set -e __inlay_python
    end
    printf '\e]7;file://%s%s\a\e]133;A;redraw=1;signed=1\a' $hostname (string escape --style=url -- $PWD)
end

function __inlay_preexec --on-event fish_preexec
    printf '\e]133;C;nonce=%s;cmdline_url=%s\a' "$__inlay_nonce" (string escape --style=url -- $argv[1])
end

function __inlay_postexec --on-event fish_postexec
    # 结束标记附带随机数：命令的输出中伪造的结束标记不会被采用。
    printf '\e]133;D;%s;nonce=%s\a' $status "$__inlay_nonce"
end
