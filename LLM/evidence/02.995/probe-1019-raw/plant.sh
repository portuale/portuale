rm -f /etc/probe1019.conf /etc/._cfg????_probe1019.conf
rm -rf /etc/config-archive/etc/probe1019.conf*
printf 'a=1\nb=1\n' > /etc/probe1019.conf
printf 'a=2\nb=1\n' > /etc/._cfg0000_probe1019.conf
find /etc -name '._cfg????_*'
