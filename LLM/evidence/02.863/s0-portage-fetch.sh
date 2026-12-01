#!/bin/sh
b=$(basename "$1" .__download__)
cp /var/tmp/p863-s0/mirror/$b "$1"
