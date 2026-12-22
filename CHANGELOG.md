changelog

v2.1.0

redesigned v3 menu, ported from the original xbox shell source.
. tabs are title case (home, discover, avatar, friends) on one line with the search, robux and settings buttons.
. only the first tab title is white, the rest are grey, like the original.
. the focus ring is an opaque outline with a white to grey gradient that spins.
. a tab opens when you let go of a, and holding a dims it.
. the avatar tab shows your round headshot.
. the robux and settings buttons use the real gold robux and settings icons.
. the hint pill sits on the bottom edge of the safe area, with the real a, b, x and y key icons.
. games rows, hero, vote bar and popup text match the original numbers.
. the image slide is 0.25 seconds.

lighting and terrain.
. the after 2022 lighting option is gone. only before 2020 and after 2020 are left.
. one soft bloom and edge vignette in every menu version.
. the 2018 avatar editor has a lit character, a soft window glow and light shafts.
. terrain is a port of the 2018 smooth terrain renderer with the real textures.
. the xbox menu avatar is smaller.

fixes.
. the robux page no longer soft locks. b goes back.
. user descriptions load again.
. pc games and the file pickers no longer start powershell, reg or taskkill, so antivirus has less to flag.

v2.0.0

new menu look (v3).
. new round tab bar with home, games, avatar and friends.
. the focus ring is a smooth outline with a light that goes around it.
. new search, robux and settings buttons in the top corner.
. new games page with a big hero, rating bar and a row of games.
. new friends page, search page and robux page.
. new bottom hint pill.
. if pc games only is on, the tab bar has no gap.

pc games.
. steam and epic games show up in the menu.
. you can add your own games and edit them.
. the edit screen layout no longer clips.
. pc games can be on, mixed or off. on works without a roblox sign in.
. play shows a loading screen, then goes back to the menu.
. icons come from steamgriddb.

configure.
. removed the renders setting.
. the buttons in the row now get an outline when selected and grow with a tween.
. the thumbs icons are the original green and red ones again. only v3 uses the white ones.

terrain and water.
. terrain uses the real roblox terrain textures from the 2017 mobile app.
. terrain has bump detail and darker steep sides.
. terrain uses the default roblox material colors when a place has none.
. water uses the real roblox wave frames, so it ripples.
. water reflects the sky and has a sun glint.

fixes and other.
. audio mutes when the window loses focus.
. fixed the dotted line in the focus ring.
. fixed tab order and left and right focus.
. fixed a double search hint.
. added an extract command to pull scripts out of rbxm files.
