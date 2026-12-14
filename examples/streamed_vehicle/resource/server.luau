--!strict
-- One car for a private demonstration. The data file is advertised by stream-files.
-- This script runs on the server. Clients are never sent Lua or a local file path.
local key = "__SHA256__"
local chassis = "3d45e1e69ec09232"
local owner = 0
local object = 0
local function tell(to: number)
    if object ~= 0 then
        net.emit(to, "sixm-vehicle:bind", object, owner, key)
    end
end
local function spawn(src: number)
    if src == 0 then return end
    if object ~= 0 then
        tell(src)
        return
    end
    local id = spawn_car(src, chassis, {handoff = true})
    if id then
        owner = src
        object = id
        print("vehicle registered id=" .. id .. " owner=" .. src .. " asset=" .. key:sub(1,12))
        tell(-1)
    else
        print("waiting for a player position")
    end
end
register_command("gt3rs", spawn, {help = "Spawn the private GT3 RS test car"})
net.on("sixm-vehicle:spawn", spawn)
net.on("sixm-vehicle:sync", tell)
on("player_left", function(player)
    if player.id == owner then
        owner = 0
        object = 0
    end
end)
