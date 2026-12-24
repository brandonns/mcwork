# Going back after an update

`server/release check` left a full copy of the server in `C:\mc\archive\before-DATE-TIME` on lilith
(world, mods and settings; not the map tiles). Run these from the folder of this repo.

## Only the mods

The server and the launchers both follow `main`, so taking the update back is one more commit:

```sh
git revert --no-edit 069ab95        # the commit that changed the mods
git push origin main
server/release restart              # waits for GitHub, stops cleanly, starts, compares the mods
```

Things that exist only in the newer mods disappear from the world. Everything else stays.

## The world too

This loses whatever was built since the copy. Do the revert and the push above first, but not the restart. Then:

```sh
lilith-power mc stop
ssh lilith 'schtasks /query /tn Minecraft /fo csv /nh'      # go on when it says "Ready"
ssh lilith 'dir /b C:\mc\archive'                           # find the copy
ssh lilith 'move C:\mc\server\world C:\mc\archive\world-after-update'
ssh lilith 'robocopy C:\mc\archive\before-DATE-TIME\world C:\mc\server\world /E /NFL /NDL'
server/release restart
```

`server/release status` says who is online and whether the mods are right, and changes nothing.
