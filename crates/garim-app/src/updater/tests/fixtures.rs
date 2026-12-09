// SPDX-License-Identifier: GPL-3.0-or-later
//! The signed fixtures of the reader's tests, as byte constants so that a
//! checkout that turns line feeds into CRLF cannot change the signed bytes.
//! The same bytes are recorded under `tests/fixtures/updater/`, with how
//! they were made in `tests/fixtures/SOURCES.md`; a test keeps the two equal.
//! The test secret key was deleted after signing; only its public key is here.

/// The test public key (minisign 2.0.0, `-G -E -W`).
pub(crate) const TEST_KEY: &str = "RWT10eSkoK0IxMw97goZP9+vjKxv7QEod1zIj0XEeshoFQ9XxBs1PTDn";

/// The public key of [`OTHER_KEY`]'s signature: a second test key.
pub(crate) const OTHER_TEST_KEY: &str = "RWTj9AuBLXEeBWNSsfygvOphEK1v54pl4rrscwE/D5AJRp6L9TiaFOhY";

/// A manifest of `format = 1`, `version = "0.1.1"`, `released = "2026-12-08"`,
/// `min_reader = "0.1.0"`, signed with the test key.
pub(crate) const GOOD: &[u8] = b"\
untrusted comment: signature from minisign secret key\n\
RUT10eSkoK0IxM5ZTQP4eba16lougKiJJZKJqE1mcRgEmzrLAXsrQ8hRP/RIZ0GiFaMhfQNK4GCf9+dhSJFEOjoVvTHM20jPLgU=\n\
trusted comment: garim updater test fixture\n\
q1QtWRzq2LY7KbBa6l47e+0XbDZNk/mPR2PhVO+e0a1aFs2UXPrUzgbGvXjBG6HnCsIbFyMW3YeoYUmewyJpBg==\n\
format = 1\n\
version = \"0.1.1\"\n\
released = \"2026-12-08\"\n\
min_reader = \"0.1.0\"\n\
";

/// The same manifest signed with a second test key that no test trusts.
pub(crate) const OTHER_KEY: &[u8] = b"\
untrusted comment: signature from minisign secret key\n\
RUTj9AuBLXEeBTxytKklwIDWtHTng7EMa6pNHm6+GIg9nnkz39X+fjj8o8BGtr4EMmI09r5nj7DyyaDssqC1zNft414DkfkhTgg=\n\
trusted comment: garim updater test fixture\n\
kQ3Cb/3Kp9wOLx1v1GmHf1GJm/F1sZ/LpBqqaUb9nsOwucX4mJlYXLrUEKH5Ppq87wGVByCOoDQj5sy9LWJeBw==\n\
format = 1\n\
version = \"0.1.1\"\n\
released = \"2026-12-08\"\n\
min_reader = \"0.1.0\"\n\
";

/// The same manifest signed with the test key in minisign's legacy format
/// (`-l`: the file itself is signed, not its BLAKE2b hash).
pub(crate) const LEGACY: &[u8] = b"\
untrusted comment: signature from minisign secret key\n\
RWT10eSkoK0IxFJNxl0C8zHEivsWRwH5cIAzL9WcXfNDK8m2/V0sJmXGlCTreq/ff7jvk2Yk2zji6UY8pbn4kgYsJHhKZ66L4gY=\n\
trusted comment: garim updater test fixture\n\
ICcpgOYuzVWjgTgHF0yR+dZHC1Vu/WiwCS1ZHbGlK87PSC+piqXmT5WHq9MlOOVvCiF/3BsEPCcpl8ODBWKGDw==\n\
format = 1\n\
version = \"0.1.1\"\n\
released = \"2026-12-08\"\n\
min_reader = \"0.1.0\"\n\
";
