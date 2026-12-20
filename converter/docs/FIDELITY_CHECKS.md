# Fidelity checks: converted content against its AC1 original

The validator (`check-car`, `check-track`, `game-check`) answers "will the game
load it". This list is the other question: **does it still look, sound and
drive like the AC1 original?** Each check compares the converted output with
its own AC1 source, or with the part it has to fit against, and flags a
difference. Fixed thresholds fail across modelling styles: compare each car
with itself.

Status:
- `done` = a check or fix exists (the validator, or the 2026-12-18 sweep);
- `new` = not checked yet.

Columns: what to check | how to measure it | what a failure looks like.

## Tier 1: visible at a glance, cheap to measure (do these first)

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 1 | Rim fits tyre across its width | rim x extent at the tyre bead radius vs bead half-width, against AC1 | rim flange stands proud / tyre pinched (GT40) | done |
| 2 | Tyre centred on its rim | AC1 tyre mid-plane vs WHEEL node | tyre beside its rim (Evora 72 mm) | done |
| 3 | Tyre reaches the rim | our tyre inner radius vs our rim radius, against AC1 | ring of daylight between rim and tyre (S14) | done |
| 4 | Rear-view mirror present | MIRROR_0 batch exists when AC1 has a centre mirror | blank rear-view mirror | done |
| 5 | Door mirrors on the correct side | MIRROR_1 batch centroid x > 0, MIRROR_2 < 0 | left mirror shows the right view | done (sweep 2: none wrong) |
| 6 | Mirror glass faces backwards | mirror batch normal vs car -z | mirror shows the sky or the dash | done (sweep 2: none wrong) |
| 7 | Mirror UVs fill 0..1 | MIRROR_x texcoords1 extent | reflection stretched or one corner only | done (stock render-target box, unit-tested) |
| 8 | Wheel positions match AC1 | WHEEL_xx world position (HUB+WHEEL bones) vs AC1 WHEEL node world | wheels outside / inside the arches | done (sweep 2) |
| 9 | Wheel positions match physics | bone wheel centres vs .suspension track/wheelbase | car floats, wheels clip on bumps | done: hubs at the physics wheels (29 of 52 cars were 20-200 mm off) |
| 10 | Tyre touches the ground at rest | wheel centre height − tyre radius vs ride height | car hovers or sinks into the road | done 2026-12-19: the car rests at AC1's solved rest (springs, packers, bump stops, heave spring, fuel; align.rs), not at the drawn model's pose. Both games draw body and wheels where the physics puts them: stock EVO cars rest below their own drawn pose (setup targets vs WHEEL_xx binds on the ground, 132 of 150 axles, median -25 mm, mx5_na -39 / -43; examples/ridetwins.rs). The drawn pose had been 30 / 35 mm high on the Miata, 33 mm on the Countach front, 26 mm on the F2004 front |
| 11 | Body ground clearance | lowest body vertex vs ground at ride height, vs AC1 | splitter through the road / lifted look | done (sweep 2) |
| 12 | Body size vs AC1 | exterior mesh width/height/length vs AC1 non-wheel bbox | car scaled wrong | done (sweep 2) |
| 13 | Body centred | exterior x extent symmetric, vs AC1 asymmetry | car offset sideways | done (sweep 2) |
| 14 | Body faces forward | exterior front (lamps, grille) at +z | car drives backwards | done (sweep 2) |
| 15 | Brake disc inside the rim | disc radius < rim barrel inner radius | disc pokes through the spokes | checked: only source quirks |
| 16 | Caliper inside the rim | caliper max radius < rim barrel inner radius, caliper within rim width | caliper clips through the rim | checked: only source quirks |
| 17 | Disc centred on the wheel | DISC_xx geometry centre vs wheel centre | disc wobbles or sits off-axis | checked: off-centre discs are in the source models |
| 18 | Disc spins, caliper doesn't | disc on DISC_xx, caliper on SUSP_xx | caliper rotating with the wheel | done (sweep 3: no caliper on a spinning bone in 54 cars) |
| 19 | Left/right rims mirror images | rim_lf vs rim_rf mirrored extents | one side's rim deeper / offset | done (sweep) |
| 20 | Every corner has its own rim | rim mesh per corner, borrowed ones noted | rear wheels wear the front design | done (sweep 3: rims kept per corner) |
| 21 | Rim blur matches its rim | blur mesh radius/width vs static rim | wheel changes size when spinning | done (sweep 3: blur = the AC1 blur; smaller blurs are the authors') |
| 22 | Tyre width vs body | body vertices inside the tyre vs AC1's own count | tyre through the fender | checked (sweep 4): body in the tyre as AC1 draws it (AC1 puts the wheels at the physics positions too) |
| 23 | Tyre radius vs model | tyres.ini radius vs AC1 tyre mesh | tyre visibly smaller/bigger than modelled | done (noted, by design) |
| 24 | Sidewall lettering kept | baked tyre texture non-empty where AC1 has decals | plain black tyres | done (the AC1 tyre colour map is baked on) |
| 25 | Steering wheel position | STEER_BASE vs AC1 STEER_HR | wheel floats in front of the dash | done (sweep 2) |
| 26 | Steering wheel turns about its column | steer bone axis vs AC1 STEER_HR z axis | wheel wobbles when turning | done (sweep 4: STEER_BASE is the AC1 STEER_HR frame, 0 mm / 0 deg on 54 cars) |
| 27 | Steering ratio matches | AC1 STEER_ANIMATION / LOCK vs EVO steer anim range | hands/wheel turn too little or too much | by construction (car.ini STEER_LOCK / STEER_RATIO copied, physics::chassis) |
| 28 | Driver eye inside the cabin | cockpit camera inside the interior bbox, below the roof | camera in the roof or in the seat | done (validator, vs stock) |
| 29 | Driver sits in the seat | driver hip vs AC1 driver_base_pos hips | driver floating / through the floor | done (stock driver seated per driver_base_pos.knh) |
| 30 | Driver hands on the wheel | wrist targets vs steering wheel rim radius | hands in the air | done (noted) |
| 31 | Driver feet reach the pedals | foot bones vs pedal positions | feet through the floor | done (car rig fixes) |
| 32 | Lamps all mapped | every lights.ini / CSP lamp mesh in a lamp section | dead headlight / brake light | done (noted) |
| 33 | Lamp function right | brake vs tail vs indicator vs reverse assignment against lights.ini | brake light on as indicator | done (sweep 3): a lamp mesh reaching both ends (6 of 384 cars, ks_alfa_romeo_gta front_lights_glass) is a low beam at the front and a tail lamp at the rear; every lights.ini function has an output lamp on 36 cars |
| 34 | Lamp colour right | emissive colour vs AC1 OFF/ON colour | white tail lights | checked: front lamps keep a clearly coloured AC1 COLOR, the rest stock colours per function |
| 35 | Lamps lit at the right time | headlights with ignition / lights switch only | headlights glowing when off | by construction (stock light stages) |
| 36 | Indicators left/right | indicator section side vs blink channel | left indicator blinks right | by construction (side per vertex) |
| 37 | Light cones / beams dropped | beam meshes not in the body | grey cone in front of the car | done |
| 38 | Glass transparent | window batches on glass shaders, alpha < 1 | black windows | done (sweep 3): AC1 glass lands on glass shaders; the 21 ksCarPaintSimple blend-1 windows / lenses (Kunos) are glass too since materials 2 (not its rim blur or decals on glass); a coloured window keeps its map as VehicleGlass colour and per-texel opacity (ks_lotus_72d yellow screen), lenses as before |
| 39 | Windows not doubled badly | exterior + copied interior glass don't z-fight | flickering windows | done (sweep 3): copied interior glass sits 2 mm inside (stock 2-4.5 mm); it was on the exterior surface |
| 40 | Livery applies | EXT_SKIN/BANNER/CARBON present | paint selector does nothing | done (validator) |
| 41 | Default skin = AC1 first skin | first livery matches AC1 skins order | car shows the wrong livery | checked: AC1 skin folder order, as AC1 (CM ui_skin.json priority not used) |
| 42 | Every AC1 skin converted | livery count vs skins folders | missing liveries | done (noted) |
| 43 | Skin textures differ per livery | skin texture hashes differ | every livery the same | done (sweep 3: distinct liveries = distinct AC1 skins) |
| 44 | Paint colour vs AC1 | single-colour paint vs AC1 skin average | wrong default colour | done (identity-ui): each livery's colour (the single colour's default = the first) is the DOMINANT colour of the main paint section (most surface; was the first section) over area-weighted points on its upward / sideways faces, as AC1 shows it (detail + paint tone; texels under a textured carbon layer left out), not the texel mean: ks_ferrari_488_gt3 Rosso Scuderia was a 38/255 grey from EXT_SKIN, now #b71013 from EXT_SKIN_2; ks_ferrari_sf15t was brown #5f312e, now #cc2411; ks_mazda_miata Classic Red #cc0606 (mean #b90505). AC1's own livery.png swatches agree (#d40000, #db0002, #db0116) |
| 45 | Year / name / brand | identity vs ui_car.json | "Ford GT40 2000" | done |
| 46 | Country / class / tags | ui_car.json class/tags mapped | GT3 listed as road car | done (identity-ui, `car::class`): every converted car carried the donor's Abarth tags (fwd, front engine, hatchback, turbo) and Road; now property_1 Road / Race / Track from "class", property_2 by year (stock boundaries), property_3 Hybrid from ers.ini, and drivetrain / engine position / body / racing class / aspiration tags as the stock rows of system\cars.table; `<id>.json` repeats property_1..3; check-car checks one tag per group, the drivetrain against CarData and the json against the package. Country: no field in CarContentData / ModdedCarContentData, nothing to map |
| 47 | Thumbnails | generated thumbnails non-empty, car centred | grey or empty car tile | done (sweep 4: thumbnails in every converted package; identity-ui: a skin without preview.jpg (chevrolet_impala's "template") takes the default skin's, check-car warns on a visual preset without a thumbnail; the AC1 preview is letterboxed centred into the 1024 square) |

## Tier 2: visible in the cockpit

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 48 | Every needle found | analog_instruments needles mapped to bones with geometry | dead gauge | done (validator). 2026-12-19: the 5 No Hesi BMW M5 / X3 M / X5 M cars animate their speed / rpm / fuel needles with CSP `[ANIMATION_...]` INPUT_AS_PROGRESS clips (speed.ksanim, rpm.ksanim, fuel_anim.ksanim; their [ANALOG_INDICATOR] sections name ARROW_ nodes the kn5 lacks). The clips turn the needle about a pivot off its node origin with a drifting axis, so they stay clips: speed / rpm -> optional animations driven by CarSpeedKmh / CarEngineRpm (INPUT_LUT as the playhead); fuel has no EVO drive (left still, noted) |
| 49 | Needle pivots right | needle bone vs AC1 needle node pivot | needle swings off the dial | done (sweep 4: every needle bone on its AC1 node, 0 mm) |
| 50 | Needle range right | needle angle at min/max vs AC1 STEP / MIN / MAX | speedo reads 2x | by construction (needles.rs: the AC1 LUT / ZERO + STEP, checked on the calibration twins) |
| 51 | Needle rotation sign | needle angle increases clockwise as in AC1 | needle runs backwards | by construction (same sign as AC1, needles.rs) |
| 52 | Rev counter matches the limiter | rpm needle at limiter vs AC1 red line | redline at wrong mark | by construction (the AC1 rpm LUT) |
| 53 | Fuel / temp / oil needles wired | channel assignment vs AC1 names | water temp shows fuel | done (fidelity rounds) |
| 54 | Digital dash shows | display pages exist when AC1 has digital items | blank screen | done (noted) |
| 55 | Digital items positioned | display item rects inside the screen mesh UV | text off the screen | done (`aceconv dash-check`, 2026-12-19: 243 cars, 1,869 AC1 items, 1,551 drawn; each page box, through its quad, within 0.65 mm of the AC1 cell in the null's plane, height and width exact, none clipped by its cluster or the page; depth: the quad 1.5 mm in front, up to 10 mm where one quad holds items at several depths. AC1's convention, POSITION the cell's bottom edge and the text along the null's -x by ALIGN, fits the screen mesh best on 762 of the 869 items where it matters (top edge 59, mirrored 37, middle 11). Fixed: no PARENT / PARENT=NULL is the car's frame (lotus_98t's LCD was blank), such items over no surface (a template's leftovers at the car's origin) left out, SIZE 0 not drawn, no 2 mm minimum size) |
| 56 | Digital font legible | traced font size vs screen resolution | unreadable digits | done (dash-check: page px per metre x SIZE, and the traced font's '8' ink height: median 44.6 px of ink, 1st percentile 11.6; 7 items under 10 px in 3 cars, AC1's own 1-2 mm text and nohesi_bmw_x5m_f95's placeholders. Fixed: a cluster wider than 128 mm dropped the 1024 page's scale (36 items in 9 cars under 10 px; ks_mclaren_570s's 3.5 mm tyre pressures 8 px of ink): the page widens to 2048 first (stock pages go to 2048 x 1024), 15 px; a mod's font in its own `fonts` folder is used (gp_2026_cad26). Left: 46 items of 5 mods whose AC1 font is missing use the stand-in font) |
| 57 | Gear indicator values | N/R/1-n mapping | shows 0 in first | by construction (GEAR binds `{{ModelCurrentCar}}.gear` as the stock ks_ferrari_f2004 / ks_lotus_emira pages do; GEAR_TX pictures follow gear_int with AC1's TRIGGER 0 = R, 1 = N, 2 = 1st; the string the game gives in first is only seen in the game) |
| 58 | Shift lights | LED thresholds vs AC1 RPM_SWITCH, ≤ limiter | lights never come on | done (validator) |
| 59 | Dash backlights | lit with headlamps / ignition as AC1 | dark dash at night | done (noted) |
| 60 | Cockpit LODs | interior LOD tris drop sanely | cabin vanishes when close | matches stock (interior LODs 5 / 10 / 20 / 50 m on every stock car and ours) |
| 61 | Interior visible from outside | interior through the windows | empty cabin from outside | matches stock (as 60) |
| 62 | Seat belts on/off | belt meshes switch | belts always on | done (noted) |
| 63 | Wipers animate | wiper anim bound | wipers frozen | done (validator: no clips) |
| 64 | Wiper sweep angle | anim rotation vs AC1 anim | wiper through the A-pillar | done (sweep 4: every converted clip replays its AC1 ksanim to 0.0 mm) |
| 65 | Shifter animates | shift anim bound and per gear | shifter frozen | done (sweep 4, as 64) |
| 66 | Paddles move | paddle anim bound | paddles frozen | done (sweep 4, as 64: paddles on STEER_BASE) |
| 67 | Pedals move | pedal layers rotation vs AC1 | pedals frozen | done (sweep 4: also the bare gas / brake / clutch / handbrake.ksanim of the drift cars and the BDC pack's wing_animations pedals -> slots 113 / 114 / 115 / 120; earlier: pedal layers noted) |
| 68 | Steering-wheel display | screens on the wheel follow it | screen stays as wheel turns | done (sweep 4: no steering-wheel part on another bone; display quads on STEER_BASE) |
| 69 | Mirror camera position | mirror camera at the mirror, facing back | mirror shows the car's inside | by construction (mirror cameras on the mirror bones) |
| 70 | Mirror VR yaw | per-side mirror yaw | mirrors aimed at the sky | done (noted) |
| 71 | Onboard cameras | cameras.ini cameras converted, positions inside/at car | chase cam inside the car | done (sweep 3: 325 cameras.ini cameras, each within 3 cm) |
| 72 | Bonnet / bumper cam | inside the car's length, above the body | camera under the bonnet | done (sweep 3): inside the body except where AC1 dash_cam.ini puts the dash cam outside (T180 5 m behind) |
| 73 | Chase cams distance | vs car length (stock band) | camera too far / clips | done (validator, vs stock) |

## Tier 3: materials and textures

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 74 | Every AC1 texture referenced | each material's AC1 textures resolve | white / pink parts | done (sweep 4: every material slot resolves; editor\ / common_assets are game files) |
| 75 | Texture not blank | converted texture mean / variance vs AC1 | flat grey part | done (sweep 4): a near-black AC1 map (black.dds, rgba000000ff, rubber, trim) was a flat 0.18 grey, 2-4x the stock black plastics (0.03..0.10, 420 stock materials); now the stock black level (0.05), and on a metal its AC1 reflection level (black-diffuse chrome 0.7, stock chrome median 0.72) |
| 76 | Normal maps right way up | green channel convention vs AC1 | inside-out bumps | done (sweep 4): AC1 and EVO share the green convention (both shaders decode x T + y cross(T,N)-side B; mesh frames measured; the F2004 twins' wood map ported unchanged, G +0.94); generated tyres / ring discs had their bitangent reversed, fixed. examples/nrmcurl.rs |
| 77 | Normal map on the right slot | no colour texture in a normal slot | rainbow shading | done (sweep 4: by the .texture source name, no diffuse in a normal slot or the reverse) |
| 78 | Alpha-tested parts | AC1 alpha-test materials keep cutout | mesh grilles turn solid | done (sweep 4): a dark cut-out map (ks_corvette_c7r window net, Countach speaker grille, F40 gradient) became a solid grey panel; now keeps its colour and cut. A multimap's alpha stays its detail mask even on _AT shaders (Countach carpet: alpha 0, solid in AC1) |
| 79 | Blended parts | AC1 blend modes kept for glass/decals | decals as black squares | done (materials 2): every cut-out (decals, grilles, stitching, LED cut-outs: 449 materials over the 54 sweep cars) set only the shader variable blendMode 2 and left the MaterialData blend state (root f2) opaque; the forward shader never cuts, only the alpha-to-coverage prepass does, so each drew as a solid square. Now f2 1 with the stock opacity scale / cutoff (2.0 / 0.2), as the 5212 stock car materials pair them (`materials::sync_blend`); kn5 blend mode 2 (alpha to coverage) cuts too |
| 80 | Decals sorted over body | decal batches after body, offset | decals flicker | done (materials 2, measured): stock car decals carry no renderOrder and sit anywhere in the section list; they float 0.3..4 mm over the body (median of per-section medians 2 mm, 26 stock cars). Ours keep the AC1 decal geometry: median 1.4 mm over 174 cut-out sections; a few mod decals sit 0.03..0.2 mm (nohesi M3 / CT5-V symbols), as in AC1 |
| 81 | Emissive parts | AC1 ksEmissive kept on lamps/screens only | body glows | done (partly) |
| 82 | Metallic / roughness | AC1 ksSpecular / ksSpecularEXP → EVO roughness band | plastic chrome, mirror-like rubber | done (sweep 4): metalness from fresnelC capped at fresnelMaxLevel, none without reflection; 454 of 23782 fleet materials were mirrors (Impala leather 0.8 under a 0.085 cap) |
| 83 | Chrome stays chrome | high-reflection AC1 materials → metallic | grey chrome | done (sweep 4, as 82; names that say chrome only raise reflective materials) |
| 84 | Carbon has its weave | carbon textures and scale kept | plain black carbon | by construction (detail layer, materials::apply_detail) |
| 85 | Detail maps tile right | detail UV scale vs AC1 detailUVMultiplier | blurry or tiny detail | by construction (layer UV scale = detailUVMultiplier) |
| 86 | Texture resolution kept | output size vs AC1 (after budget) | blurry badges | done (materials 2): full-resolution conversions keep every AC1 texture at its size (5 cars: each sourced texture the same size as AC1); the caps (colour 4096, other maps 2048) touch 8 of 4073 textures over the 54 sweep cars (4K normal / multimap maps); the 560 MB budget is never reached (largest 183 MB of mips at full size, Miata). The sweep packages are at ACECONV_TEXMAX 256 by design |
| 87 | sRGB vs linear | colour textures sRGB, data linear | washed out or too dark | done (sweep 4: colour BC1 / BC7 sRGB, normals BC6H, masks BC4; LCD / LED maps RGBA8 by design) |
| 88 | Duplicate textures merged | identical textures stored once | bloated package | done (deep pack) |
| 89 | Case-only name clashes | no two textures differing in case | wrong texture shown | done |
| 90 | Double-sided parts | AC1 double-sided materials render both sides | missing back faces | done (split) |
| 91 | Back-face winding | normals outward vs triangle winding | inside-out panels | done (sweep 4: winding follows mirrored transforms, geometry::append) |
| 92 | Smoothing kept | vertex normals vs AC1 | faceted body | done (sweep 4: vertex normals match AC1; under a non-uniform node scale ours use the inverse transpose) |
| 93 | UV seams kept | UV ranges / no collapsed UVs | stretched textures | done (sweep 4: UVs match AC1; mirrors use render-target UVs by design) |
| 94 | Disc / caliper UVs in 0..1 | stock rule | smeared disc | done (validator) |
| 95 | AO / dirt on interior | interior AO present | flat-lit cabin | done (by construction): no AC1 shader has an AO slot (slots over the 54 sweep cars: txDiffuse, txNormal, txMaps, txDetail, ...); AC1 cabins bake AO into the diffuse (Kunos INT_OCC_* on cockpit_AO.dds, the mods' *_AO materials), which is our base map. Stock keeps AO in a separate Base_AmbientOcclusionMap; ours leave it off rather than lay the donor's on other UVs |
| 96 | Damage / dirt textures | damage_dirt set present | car never gets dirty | done (materials 2): the paint had no damage / dirt maps (only the single-colour preset, with the donor Abarth's on other UVs). Now the AC1 damage shader's txDust (amount -> dust), txDamage (-> scratches), txDamageMask (zones r left, g rear, b right, a front, measured on 3 Kunos cars = the game's Damage_AreaMap rgb + Damage_AreaFrontMap r) and dent txNormal fill the five stock slots on the paint, its skins and the single-colour preset (`materials::damage_dirt`) |
| 191 | CSP config | the car's CSP config (`extension\ext_config.ini`, else CSP's `config\cars\loaded\<car>.ini`) applied before the material rules: SHADER_REPLACEMENT props / AC1 shaders / textures / blend, MESH_ADJUSTMENT and IS_VISIBLE hide / show | parts lit, coloured or shown as in plain AC1, not as players see them under CSP | done (csp-config): survey of the 399 fleet cars: 251 carry a CSP config (203 their own, 48 Kunos via CSP's loaded\); SHADER_REPLACEMENT in 188 (161 with a prop / shader / texture / blend / visibility the converter reads, 1099 sections), MESH_ADJUSTMENT in 81 (hide in 5 sections; the rest MOVE_TO reparenting). `car::csp` edits the parsed kn5 (LOD0 and LODs). Not done: CSP's MATERIAL_* library templates (166 cars: inipp expressions over CSP's own shaders), MODEL_REPLACEMENT (needs its extra kn5). Test cars (ACECONV_NO_CSP=1 = before): nohesi_audi_rs3_saloon_vlct 13 sections, 14 material edits (EXT_PLASTIC darker at CSP's ksAmbient / ksDiffuse 0.1, the cluster warning lights no longer dimmed to 0.09, INT_CLUSTER roughness 0.70 -> 0.66); ks_porsche_991_turbo_s (CSP's shipped config) windscreen and rear glass split from the lamp-glass material with their own fresnel / ambient; bdc_streetspec_aristo_v4 its RF lod_a rotor hidden (MESH_ADJUSTMENT IS_ACTIVE = 0). check-car 0 errors, game-check 0 failures on all three |

## Tier 4: geometry and LODs

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 97 | No missing parts | AC1 mesh nodes with tris vs converted batches (count / area) | missing spoiler, grille, badge | done (sweep 2: area ratio median 1.00) |
| 98 | No duplicated parts | same geometry twice (exterior + interior) | z-fighting | done (sweep 3: duplicate triangle area vs AC1; only the copied windows, now inset) |
| 99 | Hidden AC1 parts stay hidden | AC1 isRenderable / isActive false nodes left out | ghost parts | done (sweep 3: no hidden AC1 mesh drawn) |
| 100 | Damage parts hidden | AC1 damage glass / bent parts not shown | cracked glass on a new car | done (sweep 3: DAMAGE_GLASS left out) |
| 101 | Animated parts on their bones | doors, wings, pop-ups bound | doors frozen open | done (validator) |
| 102 | Door hinge axis | door anim rotation axis vs AC1 | door swings off the car | done (sweep 4, as 64) |
| 103 | Active aero moves | AC1 wing animations kept | wing never deploys | done (sweep 4): wing_animations.ini clips driven by the wing's speed controllers -> an optional animation (slot 118) with a speed LUT, as the stock GTAm / AMG GT 63 splitters (85 of 399 AC1 cars have wing animations); a wing without a speed controller that drs.ini names opens with DRS, as the stock SF-25 flap (7 cars; drs.ini becomes the car's DRS physics, CarData f14, so the flap opens with it); INVERTED kept; a wing with neither that the AC1 setup adjusts (setup.ini [WING_n]) follows the setup's wing angle (f31.f1 SetupWing, one playhead per setup click, as the stock GTAm / RX-7 / E30 / 190E / STO wings; e.g. the Aventador SV rear wing); the BDC drift cars use wing animations for CSP-driven pedals (-> the pedal slots). Checked 2026-12-19: no optional-animation drive follows the physics wing angle itself. Airbrakes (2026-12-19, exe FUN_14114c910 decoded, FORMATS "Optional animations"): a wing a BRAKE controller also moves -> f31.f20 Advanced, speed LUT + brake LUT (CarControlInputs) by max (LaFerrari rear wing / diffuser flap: full brake = fully up) or min (Huayra BC flaps: open on the brake only above 60 km/h), fitted to the AC1 chain over 0..300 km/h x brake 0..1 and kept only when clearly closer than speed alone with the wing unchanged off the brake; a brake-only flap -> f31.f4 CarControlInputs. CarSpeedKmh's force_value_when_brakes_on (brake >= 0.2 -> a fixed value) fits worse on every AC1 case, so unused. The P1's REAR_ROT airbrake (+5 deg on a 0..60 clip) is left out (noted): neither max nor min of two LUTs follows an add without tilting the wing at rest. LATG / steer / gas inputs stay at rest (pagani_huayra's per-side g flaps, Huracan Performante): CarGForce's axis sign is unproven. Only in-game: the brake threshold feel and the 5 km/h input gate |
| 104 | Pop-up headlights | animation bound to lights | lamps stay down | done (sweep 4, as 64: lights.ksanim pop-ups) |
| 105 | Exhaust tips at the tail | exhaust emitter positions vs AC1 tips | flames from the roof | done (sweep 3: every outlet within 5 cm of its flames.ini position on 39 cars; sweep 2's check read the wrong actor level and saw nothing) |
| 106 | Exhaust direction | emitter facing backwards | flames forwards | done (sweep 4: emitter rotation = flames.ini DIRECTION, side exits and upswept pipes) |
| 107 | LOD switch distances | lods.ini IN/OUT vs ours | pop-in close up | matches stock (10/20/50/100 m on every stock car) |
| 108 | LOD silhouettes | LODn bbox vs LOD0 | car shrinks at distance | checked (sweep 3): the LOD boxes follow AC1's own LOD kn5s, which drop antennas and wings |
| 109 | Author LODs used | lods from kn5 vs simplified | low-detail close up | done (noted) |
| 110 | LOD keeps wheels | wheel parts in every LOD | wheels vanish at distance | done (rims carry the stock wheel LODs) |
| 111 | Collider vs body | collider bbox vs body bbox | crashes register in mid-air | done: box around the body when the AC1 collider is unusable (was the donor's) |
| 112 | Shadow footprint | shadow box vs body | shadow too big / offset | done (noted) |
| 113 | Contact shadow under tyres | tyre shadow present | wheels float | done (sweep 4): tyre contact-shadow decals (actor f103.29 / 30, the stock Tyre_Shadow mask sized as the stock ones) when the AC1 car ships tyre shadows (396 of 399); there were none |
| 114 | Plate / number boards | plate meshes kept / skin numbers | blank plates | new |
| 115 | Antennas / thin parts | thin geometry kept (not dropped as degenerate) | missing aerial | new |
| 116a | Parts parked far away | parts wholly metres from the car (CSP option parts) | wing floating 13 m above the car, chase cam in the sky | done (sweep 2) |
| 116b | Wheels without rims | tyre generated even when the model has no rim | car keeps the donor's wheels and floats | done (sweep 2) |
| 116c | Look-alike wheel nodes | only the exact WHEEL_xx / SUSP_xx / HUB_xx / DISC_xx move | the hub upright spins with the wheel (ks_porsche_991_turbo_s) | done (sweep 3: 28 cars have look-alikes) |
| 116d | Suspension arms move | AC1 CAR_SUSP_xx.ksanim -> slots 109..112 (HUB_xx track + arm bones), as the stock F2004 / Lotus Emira | wishbones still while the wheel travels (45 AC1 cars, open-wheelers) | done (sweep 4). 2026-12-19: the hub's motion goes through every track of its node chain, so the 6 clips that leave HUB_xx / SUSP_xx still and move the arm it hangs under (ks_porsche_917_k rear: L_SUSP_1 > L_SUSP_2 > HUB_LR; both ks_maserati_250f rear: main_suspension_LR > SUSP_LR, a de Dion half) now convert instead of being skipped; parts under a wheel node below a moving arm (the 917 K's rear uprights under HUB_LR) stay with the wheel / SUSP bone, as AC1 places them |
| 116 | Triangle budget | tris vs stock range | frame-rate drop | done (noted) |

## Tier 5: physics and handling (drives like AC1)

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 117 | Final drive sane | FINAL vs setup lists | 0 km/h top gear | done |
| 118 | Gear ratios kept | gears vs AC1 (incl. gearsets) | wrong gearing | done (noted; gearsets not offered) |
| 119 | Top speed vs AC1 | ratio × radius × limiter vs AC1 | car tops out early | done (validator, error only) |
| 120 | Mass and balance | total mass, front % vs car.ini | car too light / heavy | done (noted; sweep 3: mass vs ui_car.json) |
| 121 | CoG height | vs car.ini | rolls too much | by construction (suspensions.ini CG_LOCATION, physics::chassis) |
| 122 | Inertia | body box vs AC1 | twitchy or lazy | done (clamped, noted) |
| 123 | Power curve | torque curve × throttle vs AC1 power.lut + turbo | slower than AC1 | done (sweep 3: power vs ui_car.json on 54 cars; the note gives the boosted torque) |
| 124 | Turbo boost | boost vs AC1 turbo sections | no boost | done (sweep 3: boosted power matches ui_car.json) |
| 125 | Rev limiter | limiter vs AC1 | hits limiter early | done (validator, vs stock) |
| 126 | Idle rpm | vs AC1 | stalls / revs high | done (validator, vs stock) |
| 127 | Engine braking | coast curve vs AC1 COAST | no engine braking | by construction (engine.ini COAST_REF, physics::engine) |
| 128 | Drivetrain layout | RWD/FWD/AWD vs AC1 | wrong wheels driven | done (noted) |
| 129 | AWD torque split | centre diff vs AC1 | oversteer/understeer changes | by construction (drivetrain.ini FRONT_SHARE, physics::drivetrain) |
| 130 | Differential | power/coast/preload vs AC1 | car spins / pushes | done (noted) |
| 131 | Brake torque & bias | vs AC1 brakes.ini | can't stop / locks | done (validator, vs stock) |
| 132 | Handbrake | handbrake torque vs AC1 | drift cars can't drift | by construction (brakes.ini HANDBRAKE_TORQUE, physics::chassis) |
| 133 | Springs / dampers | rates vs AC1 | wallowy / bouncy | done (noted). Setup units (2026-12-19): AC1 setup.ini SPRING_RATE_xx is kN/m (x 1000 = the suspensions.ini wheel rate; 204 of 211 fleet items hold their default that way, ks_ferrari_488_gt3 130000 N/m in 80 .. 140); a `max > 1000` filter had dropped every one, so no AC1 spring was adjustable: now wheel_rate ranges in N/m. DAMP_* are N s/m as suspensions.ini (fleet 214 of 219), unchanged. Heave springs (2026-12-19): AC1 [HEAVE_FRONT] / [HEAVE_REAR] (16 fleet cars: F1 / LMP1 / Indy / FA1) were dropped; now CarData `heaveSprings` (f2.f17, a CoiloverData per axle, front [0] / rear [1]) with AC1's SPRING_RATE / PROGRESSIVE / DAMP_*, and the setup's springs / dampers 5 and 6 with AC1's SPRING_RATE_HF / HR and DAMP_*_HF / HR ranges. Evidence: stock EVO ks_ferrari_f2004 (the only stock car with heave springs) holds AC1's k 130000 / 90000 and HEAVE_FRONT's 4610 / 5560 / 1700 / 2660 / 0.088 / 0.18 there and 6 setup springs / dampers; the exe (20260907) builds them only with four double wishbones (FUN_142229670, as AC1), runs them as AC1's HeaveSpring (FUN_1423f7fe0 / FUN_142418da0: mean hub height over design, the corners' mean collar replacing the heave's own, full force on each hub) and applies setup entries 5 / 6 only when the setup has all six (FUN_142231810). Stops: the first AC1 reaches (BUMPSTOP_UP at 500000 N/m or the packer at PACKER_RANGE - ROD_LENGTH at BUMP_STOP_RATE) as the coilover's up stop, BUMPSTOP_DN the down, Gamma 1 (linear as AC1), kept 15 mm clear of the rest. A car with one heave section (tatuusfa1) gets an inert k 0 on the other axle (the game reads [1] whenever the list is not empty). F2004 heave rate in heave mode 40 / 60 kN/m (corner only) -> 170 / 150 kN/m as AC1 |
| 134 | Ride height | setup targets and collars vs AC1's rest at the pickup points | sits too high / low | done 2026-12-19: targets = AC1's rest ride height at PICKUP_FRONT/REAR_HEIGHT over the tyre contacts, per axle (the game's setup-screen measure); collars hold AC1's load at AC1's rest travel (`suspension::collar_for`, a strut through its motion ratio; = ROD_LENGTH when no packer acts). With the heave spring now in the game the corner collar is solved for corner + heave together (they share it): ROD_LENGTH again on the F2004 (front +0.014 -> -0.010 m, rear -0.025 -> -0.040 m; rest 17.5 / 50.1 mm and ride 27 / 52 mm unchanged), sf70h 0.025 / 0.000, 919 0.020 / 0.015. AXLE rest: AC1's live axle has no packer and 500000 N/m stops (was PACKER_RANGE / BUMP_STOP_RATE), ML no packer / stops; COSMIC keeps the drawn pose (no EVO counterpart). check-car's rest estimate (stats.rs) counts the heave spring and progressive rates |
| 135 | Bump / droop travel | vs AC1 | bottoming everywhere | done (noted). Heave stops: AC1's on the axle's mean height (see 133) |
| 136 | Anti-roll bars | vs AC1 ARB | rolls wrong | by construction (suspensions.ini ARB, physics::setup) |
| 137 | Camber / toe / caster | static alignment vs AC1 setup | pulls, wears tyres | SOLVED 2026-12-19 (`physics::align`). Both games hold the hub with fixed-length rods (+ a strut's slider), square to the body at the design point, points less RIM_OFFSET on x; camber = STATIC_CAMBER + the hub's lean, toe from the tie rod's body end moved along x; so camber / toe at rest = the geometry's gain / bump steer from design to rest + STATIC_CAMBER / TOE_OUT. Checked on the game's own solves: stock mx5_na's two setups (ride 165 / 170 and 135 / 140 mm) give their camber / toe targets from their static_camber / toe_out_linear on one rest height per axle, to 0.01 / 0.003 deg (test `mx5_na_setups_resolve`). Four faults fixed: (1) the setup's camber / toe (TyreAlignment f2 / f3) are the alignment AT REST, the targets the setup screen solves f5 / f6 for; we wrote STATIC_CAMBER / the design-point toe there, so opening the setup screen moved the car off AC1's alignment. Now f2 / f3 = AC1's camber / toe at its own spring rest (corner spring + progressive, packers, bump stops, heave spring) and f5 / f6 (+ CarData basic data) are solved to give them at the converted car's rest (which follows the drawn model, not AC1's spring: mx5 / Countach rest ~30 mm lower in travel than AC1, F2004 26 mm). Fleet (397 cars, 712 DWB / STRUT axles solved): at rest differs from STATIC_CAMBER by > 0.1 deg on 544 axles (333 cars), > 0.5 on 208, median 0.27, max 2.5 deg (one monster truck's rear has no rest within 0.2 m: sag - ROD_LENGTH there). (2) Toe sign: EVO moves the rod's end by sign(hub x) sign(rod hub z) toe_out_linear (20260907 FUN_1424360e0 / FUN_14241cea0: + = toe-out everywhere), AC1 by sign(hub x) TOE_OUT (+ = toe-out only with the arm ahead): TOE_OUT was copied raw, so every tie rod behind its axle got the opposite toe - 295 axles / 273 cars (235 rears; e.g. f40 rear +0.14 -> -0.15, S13 front -0.21 -> +0.21). The setup's toe range now uses -atan(TOE_OUT / arm) with the arm's sign. (3) Caster: the setup apply (FUN_142231810) writes TyreAlignment f4 `caster` (m) over the front's top point z (WBTYRE_TOP / STRUT_CAR) on every load, absent = 0; our setups had none, so every DW / strut front (361 of 361) ran with its top ball at z 0: caster lost by a median 4.6 deg (max 13.8; mx5 4.4 -> 1.0, F2004 3.2 -> 0.4, 935 5.4 -> 1.1). f4 = the AC1 point's z now (limits fixed). (4) AC1 applies RIM_OFFSET only from suspensions.ini VERSION 2 (Suspension / SuspensionStrut::loadINI), EVO always: 66 VERSION-1 axles had a scrub offset AC1 never had; now 0 there. Twins (AC1 solved / ours / stock EVO setup, camber / toe / caster deg): mx5 F +0.21 / +0.04 / 4.4 = ours, stock -0.30 / -0.05 / 5.2; R -1.11 / +0.03 = ours, stock -0.90 / +0.12; F2004 F -3.22 / -0.15 / 3.2, stock -2.70 / +0.05 / 8.4; R -2.64 / +0.08, stock -2.50 / +0.15; Countach F -0.54 / +0.14 / 6.0, stock -1.50 / +0.05 / 8.8; R -0.16 / +0.25, stock -1.75 / +0.10; AE86 F (strut) -0.06 / +0.05 / 2.6, stock -0.80 / -0.02 / 7.4: Kunos re-set every twin's alignment (stock f5 / CarData differ from AC1's numbers, mx5's tie rod moved 1 cm), so the twins confirm the mechanism, not a value carry. Other types (2026-12-19; fleet: 10 AXLE rears, 72 COSMIC axles on 36 cars, no ML): AXLE: AC1's SuspensionAxle has no camber or toe of its own (getHubWorldMatrix = the rigid axle's matrix at the wheel end; STATIC_CAMBER unread, TOE_OUT unused), so the targets, static camber, toe_out_linear and CarData basic data are 0 and the setup's camber / toe fixed (were STATIC_CAMBER / TOE_OUT: ae86 rear toe_out 0.0001 m, 250 GTO -1.5 deg camber / 0.0004 m toe); stock EVO ae86's rear setups also carry no camber / toe targets (their f5 / f6 +-0.023 deg / -+0.00033 m per side are the game's solve of the axle's own lean / yaw); the toe-sign question is moot there. ML: no fleet car uses it and no stock car uses EVO's multi_link_data, so EVO's toe sign / static camber on it cannot be checked: unchanged (AC1's ML moves rod 4's body end by sign(x) TOE_OUT, as the wishbone). COSMIC: a CSP free multibody with no EVO counterpart: unchanged. Needs the game: setup screen readouts on a converted car (camber / toe should read the targets without re-solving), straight-line pull / rear stability of a rear-toe car (f40, S13) |
| 138 | Steering lock & ratio | vs AC1 STEER_LOCK / ratio | can't turn / twitchy | done (validator, vs stock) |
| 139 | Tyre grip curve fit | lateral RMS vs AC1 | less grip than AC1 | done (fit report). The fit is at the optimum temperature, fresh, at the ideal pressure; grip away from the optimum follows the AC1 performance curve (141) |
| 140 | Tyre compounds | all AC1 compounds converted | only one compound | done (every AC1 compound converted, noted per compound). Each compound and axle also keeps its own AC1 [THERMAL_FRONT_n] / [THERMAL_REAR_n] performance curve (F2004 soft / medium / hard optimum 70-115 / 80-120 / 90-125 C; 488 GT3 70-85 / 80-95 / 80-105 C) |
| 141 | Tyre wear / heat | thermal model vs AC1 | tyres never heat | done 2026-12-19 for grip by temperature: AC1 PERFORMANCE_CURVE -> the tyre's thermalPerformanceCurve (TyresThermalPatchData f25, a `<tyre>_tcurve.curve` beside it), points as they are (both deg C -> grip multiplier; the stock EVO curves are AC1 luts carried over: F1 2025/2026 inters = AC1 F2004 tcurvesoft.lut but the plateau). Miata optimum 75-80 C (was the eco template's 25-80), F2004 soft 70-115 (template 69-105), 488 GT3 soft 70-85 (69-105), Lotus 49 40-110 (69-105). Kept the template's, noted per tyre: the heat model (AC1 SURFACE/PATCH/CORE_TRANSFER, FRICTION_K, ROLLING_K, COOL_FACTOR drive another model), wear (AC1 grip % by virtual km vs EVO grip % by tread mm at treadConsumptionK: no stock pair calibrates km to mm) and pressure (the stock twins use class tyres, not AC1 PRESSURE_IDEAL: Countach 45 -> 30/31, F2004 23 -> 27; AC1 road ideals median 42 psi vs EVO 29-31). Open: whether EVO's heat model brings the tyres into the AC1 windows (in-game) |
| 142 | Aero CL/CD | vs AC1 wings | no downforce | done (noted; CL.A / CD.A are at the static ANGLE, before controllers). Fixed 2026-12-19: the game sets every wing named FRONT / REAR to the setup's front / rear_wing_angle (unset = 0 deg), so 251 of 399 AC1 cars ran those wings at 0 deg; the setup now carries their angles |
| 142a | Drag a car cannot have | total CD.A vs 20 m2 | top speed ~30 km/h (78 nohesi_* cars: WING_0 gain 750, reset by their CSP script) | noted (sweep 3) |
| 143 | Dynamic wings | AC1 wing controllers | wing angle frozen | done: aero.ini [DYNAMIC_CONTROLLER_n] -> WingData f17 wing_controllers (mode, input, filter, limits, LUT curve) in file order per wing, as the 7 stock cars that have them (F2004 / Supra values equal AC1's); inputs EVO lacks (RPM, CSP HEADLIGHTS / LIGHT_EXTRA_*) left out with a note; the setup's wing angle replaces the base angle the controllers start from (see 147) |
| 144 | ABS / TC | presence and levels vs AC1 electronics | missing assists | done (noted) |
| 145 | ERS / hybrid | power, battery, harvest vs AC1 | no hybrid boost | done (noted) |
| 146 | Fuel tank & burn | capacity, consumption vs AC1 | runs dry / never refuels | by construction (car.ini FUEL / MAX_FUEL) |
| 147 | Setup ranges | modifiable ranges vs AC1 setup.ini | can't adjust what AC1 could | done (noted). Wing angles (2026-12-19): AC1 setup.ini [WING_n] (202 of 399 cars) -> AeroSettings front / rear_wing_angle with AC1's MIN / MAX / STEP in degrees (unit "deg"), the wing ahead of / behind the CoG; the game applies them by wing NAME (exactly FRONT / REAR, replacing the angle), so the driving wings are renamed FRONT / REAR and any other wing of that name is renamed; one setting per axle (a second adjustable wing on an axle with another range stays fixed, noted); CSP EXT_CONTROLLER items left out. Units audit (2026-12-19, every AC1 setup.ini item against its physics-ini default over the 399-car fleet): SPRING_RATE kN/m (was dropped: fixed), CAMBER deg / tenths (step fixed), TOE_OUT 0.01 mm (now a toe angle), ROD_LENGTH 0.1 mm (174c5f7), PRESSURE psi, DAMP_* N s/m, ARB N/m, FRONT_BIAS / BRAKE_POWER_MULT / DIFF_* percent, DIFF_PRELOAD N m, FUEL l, WING_n deg: unchanged and right. AWD cars' setup diff now takes AC1 REAR_DIFF_* (the diff the drivetrain writes). Tyre pressures: the setup read a tyre field (TyresCompoundData 11) most tyres lack, so every car got 30 psi (F1-template cars 15); now each axle's tyre idealPressure - 3 psi, the stock setups' median offset (slicks 24, road 28). Not carried (no proven EVO counterpart): BUMP_STOP_RATE_xx (kN/m, 31 cars), PACKER_RANGE_xx (mm, 52), heave springs (SPRING_RATE_HF / HR), ENGINE_LIMITER, LUT / CSP items (ARB_F, DIFF_RAMP_*, CUSTOM_SCRIPT_ITEM_n) |
| 148 | Gear sets offered | ratios.rto / final.rto | no gearing choice | not offered (noted): CarSetupData has no gear or final-drive field, so AC1 GEAR_n / GEAR_SET_n / FINAL_GEAR_RATIO stay at the default ratios (drivetrain.rs notes it) |
| 149 | 0-100 / lap time vs AC1 | simulated numbers vs AC1 class | car much slower/faster | done (AI stats) |
| 150 | AI can drive it | AI lateral/braking g sane | AI crashes every corner | done (noted) |
| 151 | Damage behaviour | damage zones vs AC1 | indestructible / fragile | done (2026-12-19, `physics::damage`): suspension damage (minVelocity / gain / maxDamage / debugLog) is the car's own suspensions.ini [DAMAGE] (was the template's 40 / 0.0004 / 0.05 for every car: wrong for 70 of the 383 AC1 cars that have the section, incl. 14 that switch it off with 60 / 0 / 0); gearbox `damageRpmWindow` = drivetrain.ini [DAMAGE] RPM_WINDOW_K, none without it (was the template's 100 always); engine over-rev `nominal_rpm` = RPM_THRESHOLD even below the limiter (was moved to limiter + 500 on 25 cars); turbo threshold / K and the wing ZONE_* values were already the car's. Not carried: RPM_DAMAGE_K (EVO's EngineDamageData is template-only on stock). Damage strength in game (the units of minVelocity / gain) is unverified in game: docs/FORMATS.md "Damage" |

## Tier 6: sound

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 151a | Power from a script | power.lut empty, script*.lua present | conversion fails with no reason | done (clear error) |
| 152 | Engine on/off load | events by rpm & throttle vs AC1 | constant drone | done |
| 153 | Pitch follows rpm | pitch curve vs AC1 | engine pitch wrong | done |
| 154 | Loudness matched | LUFS vs targets | too quiet / clipping | done |
| 155 | Interior vs exterior | both banks present | same sound in and out | done |
| 156 | Limiter sound | limiter event | silent limiter | done |
| 157 | Turbo / blow-off | events present when AC1 has them | silent turbo | done |
| 158 | Gear shift / grind | events | silent shifts | done |
| 159 | Backfires | events + emitters | no pops | done |
| 160 | Horn | event | silent horn | done |
| 161 | Skid / surface sounds | game defaults bound | silent tyres | done (verified, 2026-12-19): AC1's skid_int / skid_ext / wheel / wind / bodywork are Kunos' template events (the same samples in every car checked, the drift mod too), and the game's shared events are built on those very samples: wheel.bank wheel_int / wheel_ext play AC1's Skid.wav, tyre_rolling.wav, flutter_4.wav (same frame counts) plus surfaces (grass, sand, gravel, kerbs, wet, puddles, marbles on surface_type / nd_slip / slip_ratio), environment wind plays AC1's wind.wav on the same speed / air_pressure. Every stock actor binds them (77 of 77; slots 2 / 3 / 6 / 7) and the converted actor keeps the donor's. The slot enum (AudioEventDataType, from the exe: 0 EngineInt, 1 EngineExt, 2 / 3 WheelEvent int / ext, 6 WindEffect, 7 Bodywork, 8 Turbo, 9 Backfire, 10 Brakes, 11 WheelHub, 12 GearBox, 13 Transmission, 14 Horn, 15 Hit, 16 Indicators, 17 Refuel) has no skid, surface or traction-control slot: a mod car declares nothing more. Left: the custom skid samples of 83 and wind samples of 71 of 397 installed AC1 car banks (all mods but the R18's wind) - AC1's skid events have no parameters (sounds.ini [SKIDS] drives them from code), so carrying one means rebuilding the game's wheel event around it; AC1's [SKIDS] / [WIND] / [TYRE_ROLLING] gains, tractioncontrol_int / _ext, gear_grind and door have no counterpart. bodywork_race (20 stock GT-type race cars) vs bodywork_street (the donor's; also the stock cup cars and single seaters) not chosen: no clean rule |
| 162 | Wind / transmission whine | events | missing whine | done (verified, 2026-12-19): AC1 `transmission` (82 of the 183 cars in AC1's shared GUIDs.txt) becomes the car's own slot-13 event with throttle -> throttle_position and drivetrain_speed -> the `ac1_drivetrain_speed` follower in AC1's km/h (fullmetal_rx7_drift: the same -80 -> -6 dB fade at 2.1 -> 100 km/h, the same throttle curve). A muted or missing AC1 transmission (ks_mazda_miata: master at -80 dB; ferrari_458, ks_porsche_911_gt3_r_2016: none) keeps the donor's transmission_generic, as 72 of 77 stock actors have one: a whine AC1 did not play (OURS, left). Wind: the game's shared event (row 161) |
| 163 | Sound positions | engine sound at engine (front/mid/rear) | mid-engine sounds front | done: the actor slots' f5 positions follow AC1's emitter points (sounds.ini [ENGINE] POSITION, Kunos' AC Audio Pipeline 1.9: front = the front axle, rear = 0.5 m ahead of the rear axle for mid and rear engines, absent = the CoG; backfire 0.5 m behind the rear axle; horn at the CoG) for engine_int / engine_ext / turbo / gearbox / transmission / backfire / horn (`sound::slots::place`). Before, every slot sat at the donor's origin (mid-wheelbase, on the ground), as on 71 of 77 stock actors - also the mid-engined 296 GTB, Huracan, R8; the 911 Cup / R / GT2 RS CS / 935 / 205 T16 put the engines at (0, 0.4, -1.25), the NSX at (0, 0.8, -1.0). Of 399 installed AC1 cars 232 say front, 140 rear, 1 middle (-> CoG, noted). ferrari_458: engine (0, 0.34, -0.83), backfire (0, 0.34, -1.83); ks_mazda_miata: engine (0, 0.31, 1.14). Heights OURS (the SDK figure is a plan view): axle wheel-centre height, the CoG's |

## Tier 7: package / game integration

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 164 | Loads in the game | game-check | crash / missing car | done |
| 165 | Car listed in the right class | class mapping | car in the wrong menu | done (identity-ui, see 46): car select filters on property_1..3 and groups sub_categories (components.js TagGroups); a GT3 is now Race + gt3, an F1 car Race + open_wheel + formula. In-game menu listing not yet seen |
| 166 | Localised names | en.loc entries for car, presets, setup | raw ids in the UI | done (validator) |
| 167 | Brand badge | brand art present | blank badge | done (validator) |
| 168 | Unique id | no clash with stock / other mods | car replaces another | done |
| 169 | Multiplayer digest | client/server match | version mismatch | done |
| 170 | Package size | vs AC1 size | huge download | done (deep pack) |

## Tracks (same idea, track stage)

| # | Check | Measure | Failure looks like | Status |
|---|---|---|---|---|
| 171 | Every layout converted | layouts vs AC1 folders | missing layout | done |
| 172 | Track scale / orientation | road length vs AC1 ideal line length | shrunk track | new |
| 173 | Road surface where AC1 has it | surface ids per mesh vs surfaces.ini | grass physics on tarmac | new |
| 174 | Kerbs are kerbs | kerb surface keys | no kerb rumble | new |
| 175 | Walls collide | wall meshes in collision | drive through walls | new |
| 176 | No invisible walls | collision without visuals | hit thin air | new |
| 177 | Ground has no holes | road mesh gaps under the AI line | fall through the world | new |
| 178 | Spawn points on the road | grid/pit spots on a road surface, facing the line | start in the grass / backwards | done (partly) |
| 179 | Pit lane & limiter | pit spline, limiter zone vs AC1 | no pit limiter | done |
| 180 | Timing lines | start/finish and sectors vs AC1 | laps don't count | new |
| 181 | AI line on the road | AI spline over road surfaces | AI drives in the grass | new |
| 182 | AI line direction | matches layout direction | AI drives backwards | new |
| 183 | DRS zones | vs AC1 | no DRS | done |
| 184 | TV cameras | vs AC1 cameras | replays from nowhere | done |
| 185 | Sun / time zone / climate | vs AC1 lighting | night at noon | done (partly) |
| 186 | Track textures | road textures, decals, markings | white road | new |
| 187 | Trees and grass | vegetation count vs AC1 | bald track | done |
| 188 | Lights at night | CSP lights converted | dark night track | done |
| 189 | Track map / thumbnails | UI images | blank map | done |
| 190 | Track audio zones | reverb / zones | dead silence | done |

## How to run them

Build on the 2026-12-18 sweep harness: convert a sample one car at a time at
idle priority with `ACECONV_TEXMAX=256`, unpack the meshes, actor and data,
read the AC1 kn5 in the WHEEL / node frames, compare per car, and group
warnings across cars so systematic problems stand out from one-offs.
