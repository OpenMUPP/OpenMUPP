# openmupp

The host tools of the [OpenMUPP](https://github.com/OpenMUPP/OpenMUPP) debug probe.
The package gives the command `mupp`.

## Install

```sh
pipx install ./host
```

Run this command in the root of the repository.
On Linux, install the udev rules in `etc/` (`70-openmupp-*.rules`) to get access to the probe without `sudo`.

## Use

```sh
mupp show
mupp status --json
mupp switch cmsis-dap
mupp --help
```

The main [README](https://github.com/OpenMUPP/OpenMUPP#tools) describes each command.
`python -m openmupp` is the same as `mupp`.

## Tests

The tests need no hardware and no `pyusb`. They give a fake `usb` module to `openmupp.cli.main()`.

```sh
pip install -e "./host[test]"
pytest host
```
