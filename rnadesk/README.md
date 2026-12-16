# rnadesk

Desktop window for the NetActuate API. It uses the `rnaapi` crate.

`API_KEY` is required. `API_ADDRESS` is optional and defaults to `https://vapi2.netactuate.com/api/`.

The window opens on Servers. The sections match `rnatui`: Servers, SSH keys, Locations, DNS, and Account. On Servers the actions are Create server, On, Off, Reboot, Rebuild, Terminate, and Cancel. The selected server also has Jobs, Address, and Bandwidth.

```bash
cargo build --release -p rnadesk
```
