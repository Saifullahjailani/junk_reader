Feature: Files from anyone are read safely
  What is unpacked, at every layer, is held to MAX_RATIO times the size of the file, and
  refused as it gets past it, before more is unpacked. Memory stays bounded. Errors of
  the system pass as they are, also from under libarchive. Only what needs libarchive
  needs it.

  Scenario Outline: A bomb of <kind> is refused as it is unpacked
    Given what is unpacked may be only 400 times its packed size
    And 1 MiB of zeros packed as "<layers>"
    When it is opened
    Then it is refused with "the <kind> file inflates past the size limit (a bomb?)"

    Examples:
      | layers    | kind  |
      | gzip      | gzip  |
      | gzip+gzip | gzip  |
      | bz2       | bz2   |
      | xz        | xz    |
      | zstd      | zstd  |
      | lzip      | lzip  |

  Scenario: Whatever its ratio, a file may unpack to 256 MiB, and no more
    Given "a.gz" gzipped from 300 MiB of zeros
    When it is opened
    Then it is refused with "the gzip file inflates past the size limit (a bomb?)"

  Scenario: A file of zeros passed over in a tar.gz is a bomb too
    Given what is unpacked may be only 400 times its packed size
    And 1 MiB of zeros before users.csv in "a.tar.gz"
    When it is opened
    Then it is refused with "the gzip file inflates past the size limit (a bomb?)"

  Scenario: A sparse file in a tar is held to the size limit
    Given what is unpacked may be only 400 times its packed size
    And a tar holding a sparse users.csv of 8 MiB
    When it is opened
    Then it is refused with "the file in the archive inflates past the size limit (a bomb?)"

  Scenario Outline: Files passed over in a <kind> are held to the size limit
    Given what is unpacked may be only 400 times its packed size
    And 1 MiB of zeros before users.csv in "a.<kind>"
    When it is opened
    Then it is refused with "inflates past the size limit (a bomb?)"
    When "users.csv" in it is opened
    Then it is refused with "inflates past the size limit (a bomb?)"
    When it is listed
    Then it is refused with "inflates past the size limit (a bomb?)"

    Examples:
      | kind    |
      | 7z      |
      | cpio.gz |

  Scenario: Links and devices in a tar are passed over, and never followed
    Given a tar holding links and a device named users.csv, and then data.csv
    When it is opened
    Then the member is "data.csv"
    And the data is the CSV
    When "users.csv" in it is opened
    Then it is refused with "no file 'users.csv' in the archive"

  Scenario Outline: A name that goes out of the archive is only a name: <name>
    Given an archive "a.<kind>" holding:
      | name   | size |
      | <name> | 22   |
    When it is opened
    Then the member is "<name>"
    And the data is that of "<name>"

    Examples:
      | kind | name                 |
      | tar  | ../../evil/users.csv |
      | zip  | ../../evil/users.csv |
      | cpio | ../../evil/users.csv |
      | tar  | /etc/users.csv       |

  Scenario: A file after one of exactly 1 MiB in a 7z is read
    Given an archive "a.7z" holding:
      | name      | size    |
      | big.txt   | 1048576 |
      | users.csv | 22      |
    When "users.csv" in it is opened
    Then the data is that of "users.csv"

  Scenario Outline: A decompressor holds at most MAX_WINDOW: <kind>
    Given a decompressor may hold only 1 MiB
    And the numbers packed as "<kind>" with a window of 8 MiB
    When it is opened
    Then it is refused with "the <kind> file can't be read: <why>"

    Examples:
      | kind | why                                   |
      | xz   | Memory usage limit                    |
      | lzma | Memory usage limit                    |
      | zstd | Unable to decompress Zstandard data: Frame requires too much memory |

  Scenario: A zip that lists too many files is refused
    Given a zip may list its files in at most 100 bytes
    And an archive "a.zip" holding:
      | name  | size |
      | a.csv | 1    |
      | b.csv | 1    |
      | c.csv | 1    |
    When it is opened
    Then it is refused with "the zip file lists too many files"
    When it is listed
    Then it is refused with "the zip file lists too many files"

  Scenario: A zip whose list of files is past 16 MiB is refused before it is read
    Given a zip whose list of files is 17 MiB, of one file
    When it is opened
    Then it is refused with "the zip file lists too many files: their list is larger than 16 MiB"

  Scenario: A name given twice in a zip is its first file, as in a tar
    Given a zip holding "users.csv" twice, the first one larger
    When it is opened
    Then the member is "users.csv"
    And the data is b"id\n1\n2\n"
    When it is listed
    Then the listed names are ["users.csv", "users.csv"]

  Scenario: The files of a tar are not kept in memory as it is read
    Given 20000 empty files before users.csv in "a.tar.gz"
    When it is opened, watching memory
    Then the data is the CSV
    And at most 12 MB of memory was taken

  Scenario Outline: A disk that fails under <layers> is the system's error
    Given the numbers packed as "<layers>"
    And reading a file fails after its first read
    When it is opened
    Then it fails with the system's error "Input/output error"

    Examples:
      | layers    |
      | bz2       |
      | tar       |
      | gzip+tar  |
      | zip       |
      | zip+cpio  |

  Scenario Outline: Without libarchive, <layers> is read
    Given users.csv packed as "<layers>"
    And libarchive can't be loaded
    When it is opened
    Then the data is what was packed

    Examples:
      | layers   |
      | none     |
      | gzip     |
      | bz2      |
      | xz       |
      | zstd     |
      | zip      |
      | gzip+tar |

  Scenario Outline: Without libarchive, a <kind> is listed
    Given users.csv packed as "<kind>"
    And libarchive can't be loaded
    When it is listed
    Then the listed names are ["README", "users.csv"]

    Examples:
      | kind |
      | zip  |
      | tar  |

  Scenario Outline: Without libarchive, a <layers> is refused, saying what to install
    Given users.csv packed as "<layers>"
    And libarchive can't be loaded
    When it is opened
    Then it is refused with "the <what> can't be read without the libarchive library: install it"

    Examples:
      | layers    | what        |
      | 7z        | 7z archive  |
      | cpio      | cpio archive |
      | gzip+lzip | lzip file   |
      | zip+cpio  | cpio archive |

  Scenario: junk_reader imports where libarchive can't be loaded
    Then junk_reader reads a gzip file where libarchive can't be loaded

  Scenario Outline: A tar header too long to hold is refused before it is read
    Given a tar.gz whose first header is a "<kind>" record of 2 MiB
    When it is opened
    Then it is refused with "the tar archive can't be read: a header of 2,097,152 bytes"

    Examples:
      | kind |
      | L    |
      | K    |
      | x    |
      | g    |

  Scenario Outline: A path that is no regular file is refused at once: <what>
    Given "t.csv" is <what>
    When it is read
    Then reading is refused with "it is not a regular file"

    Examples:
      | what                    |
      | a FIFO nobody writes to |
      | a link to /dev/zero     |

  Scenario: A long name in an archive is cut short in the reason
    Given a tar holding one file named "x" * 500000 + ".bin"
    When it is read
    Then reading is refused with "the archive holds no data file junk_reader knows by its name; choose one (xxx"
    And the reason has at most 400 characters

  Scenario Outline: libarchive runs no program to take off a compression: <layers>
    Given programs on the PATH named "zstd,lz4,lzip,gzip,bzip2,xz,lrzip", that note when they run
    And libarchive has only "zlib/1.2.12 liblzma/5.4.3 bz2lib/1.0.8"
    And users.csv packed as "<layers>"
    When it is opened
    Then the data is what was packed
    And none of them ran

    Examples:
      | layers         |
      | zstd+cpio      |
      | zstd+xz+cpio   |
      | gzip+cpio      |
      | lzip           |

  Scenario Outline: A <kind> file is refused when libarchive has no library for it
    Given programs on the PATH named "lz4,lzip", that note when they run
    And libarchive has only "<libraries>"
    And a file "a.csv.<suffix>" holding <data>
    When it is opened
    Then it is refused with "the <kind> file can't be read: this libarchive has no <library>, and junk_reader runs no program to unpack it"
    And none of them ran

    Examples:
      | kind | suffix | libraries   | library | data                          |
      | lz4  | lz4    | zlib/1.2.12 | liblz4  | b"\\x04\\x22\\x4d\\x18\\x00\\x00\\x00\\x00" |
      | lzip | lz     | zlib/1.2.12 | liblzma | b"LZIP\\x01\\x00\\x00\\x00"         |
