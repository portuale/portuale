# usage: key.sh <tag> <keys-printf-string>
tag=$1; keys=$2
podman exec pa-a sh /root/plant.sh >/dev/null
podman exec pa-a sh -c 'printf "before: "; tr "\n" " " </etc/probe1019.conf; echo' > $tag.before.txt
podman exec pa-a attach_client --socket /run/portuale/agent.sock --run /usr/bin/sestante dispatch-conf > $tag.run.txt 2>&1
J=$(sed 's/job=//' $tag.run.txt)
printf "$keys" | timeout 60 podman exec -i pa-a attach_client --socket /run/portuale/agent.sock --job $J --linger-ms 3000 > $tag.attach.txt 2>$tag.attach.err; echo "attach rc=$?" >> $tag.attach.err
podman exec pa-a sh -c 'printf "after: "; tr "\n" " " </etc/probe1019.conf; echo; ls /etc/._cfg* 2>&1; find /etc/config-archive -type f 2>&1' > $tag.after.txt
echo "job=$J"
