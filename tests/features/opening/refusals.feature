Feature: What can't be read is refused, with the reason
  It is never a file that just ends early: its last rows would be missed by nobody.
  Errors of the system are not the file's fault, and pass as they are.

  Scenario: More than 4 layers are refused
    Given users.csv packed as "gzip+gzip+gzip+gzip+gzip"
    When it is opened
    Then it is refused with "it is packed more than 4 times: there is a gzip in it"

  Scenario Outline: A <kind> in a compressed file can't be read as a stream
    Given users.csv packed as "gzip+<kind>"
    When it is opened
    Then it is refused with "a <kind> inside a compressed file or another archive can't be read as a stream: unpack the outer layer first"
    When it is listed
    Then it is refused with "a <kind> inside a compressed file or another archive"

    Examples:
      | kind |
      | zip  |
      | 7z   |

  Scenario: A zip in another archive can't be read as a stream
    Given users.csv packed as "cpio+zip"
    When it is opened
    Then it is refused with "a zip inside a compressed file or another archive"

  Scenario Outline: A compressed file that is <damage> is refused
    Given the numbers packed as "<kind>", <damage>
    When it is opened
    Then it is refused with "the <kind> file can't be read"

    Examples:
      | kind | damage                     |
      | gzip | with a byte flipped at 40 |
      | gzip | cut in half               |
      | gzip | without its last 3 bytes  |
      | bz2  | with a byte flipped at 40 |
      | bz2  | cut in half               |
      | bz2  | without its last 3 bytes  |
      | xz   | with a byte flipped at 40 |
      | xz   | cut in half               |
      | xz   | without its last 3 bytes  |
      | lzma | with a byte flipped at 40 |
      | lzma | cut in half               |
      | lzma | without its last 3 bytes  |
      | zstd | with a byte flipped at 40 |
      | zstd | cut in half               |
      | zstd | without its last 3 bytes  |
      | lzip | with a byte flipped at 40 |
      | lzip | cut in half               |
      | lzip | without its last 3 bytes  |

  Scenario Outline: A broken second stream of <kind> is refused
    Given a <kind> stream and then a broken one
    When it is opened
    Then it is refused with "the <kind> file can't be read"

    Examples:
      | kind |
      | bz2  |
      | xz   |

  Scenario: A stored gzip with a wrong CRC is refused
    Given the CSV in a stored gzip with a wrong CRC
    When it is opened
    Then it is refused with "the gzip file can't be read: CRC check failed"

  Scenario Outline: A zip <broken> is refused
    Given a zip of users.csv <broken>
    When it is opened
    Then it is refused with "<why>"

    Examples:
      | broken                  | why                                                    |
      | cut at 60 bytes         | the zip file can't be read                             |
      | with method 99          | the zip file can't be read                             |
      | marked as encrypted     | the zip file can't be read: users.csv in it is encrypted |
      | stored with a wrong CRC | the zip file can't be read: Bad CRC-32                 |
      | with a packed size that lies | the zip file can't be read: Overlapped entries   |
      | with a size that lies        | the zip file can't be read: Bad CRC-32           |

  Scenario Outline: A zip <broken> can't be listed
    Given a zip of users.csv <broken>
    When it is listed
    Then it is refused with "<why>"

    Examples:
      | broken                          | why                                       |
      | cut at 60 bytes                 | the zip file can't be read                |
      | with a name said to be UTF-8    | the zip file can't be read: 'utf-8' codec |

  Scenario Outline: A tar <broken> is refused
    Given a tar of users.csv <broken>
    When it is opened
    Then it is refused with "the tar archive can't be read"

    Examples:
      | broken                |
      | with its sum zeroed   |
      | cut at 700 bytes      |

  Scenario: A tar with its sum zeroed can't be listed
    Given a tar of users.csv with its sum zeroed
    When it is listed
    Then it is refused with "the tar archive can't be read"

  Scenario Outline: A RAR head with nothing after it goes to libarchive
    Given a file "users.rar" that starts with <head> and then 64 zero bytes
    When it is opened
    Then it is refused with "the rar archive can't be read"

    Examples:
      | head                       |
      | b"Rar!\x1a\x07\x00"       |
      | b"Rar!\x1a\x07\x01\x00"   |

  Scenario: A 7z that is cut is refused
    Given a 7z of users.csv cut at 40 bytes
    When it is opened
    Then it is refused with "the 7z archive can't be read"

  Scenario: A broken gzip in a 7z is refused
    Given a 7z holding a broken users.csv.gz
    When it is opened
    Then it is refused with "the gzip file can't be read"

  Scenario: A bomb is refused
    Given a file in an archive may be only 400 times its packed size
    And an archive "bomb.zip" holding 1 MiB of zeros
    When it is opened
    Then it is refused with "the file in the archive inflates past the size limit (a bomb?)"

  Scenario: A bomb is refused before its data is given
    Given a file in an archive that may give 10 of its 20 bytes
    When 16 bytes of it are read into an empty buffer
    Then it is refused with "inflates past the size limit"
    And the buffer is still empty

  Scenario: Too many open files is no fault of the file
    Given users.csv packed as "zip"
    And the system can open only one file at a time
    When it is opened
    Then it fails with the system's error "Too many open files"
    When it is listed
    Then it fails with the system's error "Too many open files"

  Scenario Outline: Every stream it opens is closed
    Given users.csv packed as "zip+cpio"
    And every stream it opens is watched
    When <member> in it is opened
    Then every stream it opened is closed

    Examples:
      | member        |
      | "users.cpio"  |
      | "missing.csv" |
