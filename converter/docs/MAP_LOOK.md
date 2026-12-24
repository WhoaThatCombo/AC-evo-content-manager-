# The look of built maps

What stock tracks do, what the map builder does, and what is still missing.
Colours are linear brightness (0 to 1), measured on the game's own files.

## Done (first round)

| | stock | before | now |
|---|---|---|---|
| brightness of a lawn | 0.084 (Brands Hatch), 0.088 (Monza) | 0.13 | 0.07 to 0.10 |
| red over green | 0.80 to 0.89 | 1.03 to 1.12 | 0.76 to 0.95 |
| tufts per m² beside the road | 5 (Brands Hatch), 11 (Imola) | 1.4 to 4 | 7 to 9 |
| road edge | a strip of earth, dry grass, stones | a straight line | a see-through strip, 1.6 m |
| race tarmac | dark streaks of rubber | bare, with cracks | streaks of rubber |
| horizon | hills, woods | a plain, a row of trees | three ranges, more woods |

Facts worth knowing:
- A tuft's mesh says which share of its places is drawn at each distance.
  `grass_2_b4` keeps 60 % past 5 m, 15 % past 20 m and 4 % past 40 m;
  `grass_2_b3_lod0_ext` keeps 80, 40 and 30 % (8, 30, 60 m).
- The game's setting for grass thins them again. At Medium about a third is
  left, so the colours of the ground count for more than the tufts.
- Tufts and the game's bushes are multiplied by the map's pigment picture.
  `bush_05`, `wild_grass` and `thatching_grass` come out nearly black on ours.
- Far trees stand on the mesh of the far land, not on its formula: the two
  are up to 5 m apart.

A road with `"roadside": "none"` gets no frayed edge and no bushes.

## Left for a second round, by weight

1. Towns: wide pavements of one grey picture. They want slabs, stains, joints
   and gullies, and some weeds along the walls.
2. Places of concrete and gravel: soft rectangles. They want the frayed edge
   that roads have now.
3. Tunnel walls: one picture of concrete that repeats every 4 m. They want a
   dirty foot, streaks, joints and a second pattern over it.
4. Country roads: ditches, field paths, fences, poles by themselves.
5. The road's own picture repeats every 32 m, on race tracks and others: long
   straights would gain from a second, slower pattern.
6. Water: a white cross pattern far out on the sea.
7. The game's own bushes and tall grass, with a material of ours that leaves
   the pigment out.
