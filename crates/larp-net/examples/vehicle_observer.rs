//! Independent loopback client for the vehicle experiment. No graphics or game files.
//! Run with a loopback endpoint, its public certificate fingerprint, a cache and a timeout.
//! Add the expected asset digest to measure joining without requiring a driver.
use larp_net::{Client, Event, Identity};
use std::{
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};

fn main() {
    let mut args = std::env::args().skip(1);
    let addr = args.next().expect("address");
    assert!(addr.parse::<SocketAddr>().unwrap().ip().is_loopback());
    let pin = args.next().expect("server fingerprint");
    let cache = PathBuf::from(args.next().expect("cache"));
    let seconds = args
        .next()
        .unwrap_or_else(|| "30".into())
        .parse::<u64>()
        .unwrap()
        .clamp(1, 900);
    let asset = args.next();
    let start = Instant::now();
    let client = Client::connect_streaming(
        &addr,
        "RoadObserver",
        Identity::generate().unwrap(),
        Some(&pin),
        Some(188),
        cache,
    )
    .unwrap();
    let mut binding = None;
    let mut seen = None;
    let mut count = 0usize;
    let mut peak = 0f32;
    let mut first = None;
    let mut joined = false;
    let mut next = start;
    while start.elapsed() < Duration::from_secs(seconds) {
        if client.joined() && !joined {
            joined = true;
            println!("observer joined elapsed_ms={}", start.elapsed().as_millis());
            if let Some(hash) = &asset {
                let (size, received, us) = client
                    .downloads
                    .as_ref()
                    .and_then(|d| d.verified(hash))
                    .expect("required asset missing");
                println!(
                    "verified size={size} received={received} reused={} time_us={us}",
                    size - received
                );
                client.close();
                return;
            }
        }
        for event in client.events() {
            if let Event::Refused(_) | Event::Disconnected(_) = event {
                panic!("observer connection ended");
            }
        }
        if joined
            && let Some((id, owner, epoch, hash)) = client.with_view(|v| {
                let object = v
                    .objects
                    .values()
                    .find(|o| o.vehicle_asset.is_some() && Some(o.owner) != v.id)?;
                let key = object.vehicle_asset.as_deref()?;
                let next = (object.id, object.owner, object.owner_epoch);
                if binding == Some(next) {
                    return None;
                }
                Some((object.id, object.owner, object.owner_epoch, key.to_owned()))
            })
        {
            let downloads = client.downloads.as_ref().unwrap();
            assert_eq!(
                downloads.vehicle(Some(&hash)).as_deref(),
                Some(hash.as_str())
            );
            let (size, received, us) = downloads.verified(&hash).expect("unverified vehicle");
            println!(
                "observer binding id={id} owner={owner} epoch={epoch} digest={hash} size={size} received={received} reused={} time_us={us}",
                size - received
            );
            binding = Some((id, owner, epoch));
            seen = None;
        }
        if let Some((id, owner, epoch)) = binding
            && let Some((seq, p, speed, lights, body)) = client.with_view(|view| {
                let object = view.objects.get(&id)?;
                if object.owner != owner
                    || object.owner_epoch != epoch
                    || view.id == Some(owner)
                    || object.model != 0x3d45_e1e6_9ec0_9232
                {
                    return None;
                }
                let s = &view.object_states.get(&id)?.0;
                Some((s.seq, s.pos, s.speed, s.lights.map(|l| l.flags), s.aim[0]))
            })
            && seen != Some(seq)
        {
            count += 1;
            seen = Some(seq);
            let from = first.get_or_insert(p);
            peak = peak.max((p[0] - from[0]).hypot(p[1] - from[1]));
            if Instant::now() >= next {
                println!(
                    "observer object id={id} seq={seq} pos={:.3},{:.3},{:.3} speed={speed:.2} lights={lights:?} body={body:.4}",
                    p[0], p[1], p[2]
                );
                next = Instant::now() + Duration::from_millis(400);
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    client.close();
    assert!(asset.is_none(), "timed out before asset verification");
    println!("observer distinct_states={count} max_from_first={peak:.2}m");
    assert!(
        count >= 2,
        "the observer needs at least two distinct updates"
    );
}
