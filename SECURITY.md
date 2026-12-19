# Security and safety

OpenDTF controls physical hardware, so we treat **safety bugs** like security bugs. A safety bug is anything that could:
- move the carriage, the capping tray or the film when it shouldn't, or past its limits;
- leave the ink pump running;
- write to the printer board's flash memory.

## Reporting

Please report security and safety problems **privately**, through GitHub's [private vulnerability reporting](https://github.com/Astryx-Labs/opendtf/security/advisories/new). Don't open a public issue for them. Include:
- the printer model and the OpenDTF version or commit;
- what you ran;
- what happened, and what you expected.

We'll reply as soon as we can, and credit you in the fix unless you'd rather not be named.

For ordinary bugs, open an issue.
