# Run in a separate, non-interactive channel. Emit counters only, in bytes and ticks.
export LC_ALL=C
PATH=/usr/bin:/bin:/usr/sbin:/sbin
export PATH
if [ -r /proc/stat ] && [ -r /proc/meminfo ]; then
    awk '
        $1 == "cpu" {busy=$2+$3+$4+$7+$8+$9; total=busy+$5+$6}
        $1 == "MemTotal:" {mem=$2}
        $1 == "MemAvailable:" {avail=$2}
        $1 == "SwapTotal:" {swap=$2}
        $1 == "SwapFree:" {free=$2}
        $1 ~ /:$/ && $1 != "lo:" && NF >= 17 {rx+=$2; tx+=$10}
        END {
            if (!total || !mem || avail=="") exit 1
            printf "oreo %.0f %.0f %.0f %.0f %.0f %.0f %.0f %.0f\n", busy,total,(mem-avail)*1024,mem*1024,(swap-free)*1024,swap*1024,rx,tx
        }
    ' /proc/stat /proc/meminfo /proc/net/dev
elif [ "$(uname -s)" = Darwin ]; then
    # Local callers supply Mach ticks. On remote Macs use top's second interval.
    if [ "$#" = 0 ]; then
        set -- $(top -l 2 -s 1 -n 0 | awk '/CPU usage:/ {used=100-$7} END {print used, 0}')
    fi
    mem=$(sysctl -n hw.memsize) || exit 1
    used=$(vm_stat | awk '/page size/ {sz=$8} /Anonymous pages|Pages wired down|Pages occupied by compressor/ {n+=$NF} END {printf "%.0f",n*sz}')
    swap=$(sysctl -n vm.swapusage | awk '{printf "%.0f %.0f",$6*1048576,$3*1048576}')
    net=$(netstat -ibn | awk '$3 ~ /^<Link/ && $1 !~ /^lo[0-9]/ {rx+=$(NF-4); tx+=$(NF-1); n++} END {if(n) printf "%.0f %.0f",rx,tx}')
    echo oreo "$1" "$2" "$used" "$mem" "$swap" "$net"
else
    exit 1
fi
