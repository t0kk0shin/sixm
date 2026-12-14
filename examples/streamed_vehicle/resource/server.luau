--!strict
-- The engine drives the stock chassis. The server resolves the body from
-- this resource's published stream and carries its digest on the object.
local chassis = "3d45e1e69ec09232"
local cars: {[number]: number} = {}
local function spawn(src: number)
    if src == 0 or cars[src] then return end
    local id = spawn_car(src, chassis, {asset = "vehicles/preview.s6car", handoff = true})
    if id then
        cars[src] = id
        print("vehicle registered id=" .. id .. " owner=" .. src)
    else
        print("waiting for a player position and a published vehicle asset")
    end
end
register_command("demo_car", spawn, {help = "Spawn this resource's demo car"})
net.on("sixm-vehicle:spawn", spawn)
on("player_left", function(player)
    cars[player.id] = nil
end)
