Feature: Whole dumps of each server, taken apart into tables and rows

  Scenario: A MySQL dump
    Given the dump:
      """
      -- MySQL dump 10.13
      /*!40101 SET NAMES utf8mb4 */;
      DROP TABLE IF EXISTS `users`;
      CREATE TABLE `users` (
        `id` int(11) NOT NULL AUTO_INCREMENT,
        `name` varchar(255) COLLATE utf8mb4_bin DEFAULT 'x, y',
        `balance` decimal(10,2) DEFAULT NULL,
        `is_admin` tinyint(1) NOT NULL DEFAULT '0',
        `created` datetime DEFAULT NULL,
        `photo` blob,
        PRIMARY KEY (`id`),
        KEY `name` (`name`)
      ) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
      LOCK TABLES `users` WRITE;
      INSERT INTO `users` VALUES (1,'O\'Brien; (x)',1.10,1,'2026-01-01 10:00:00',NULL),
      (2,' Zoë ',NULL,0,NULL,_binary 'ab'),(3,'a\nb',-5,0,NULL,0xFF);
      INSERT INTO `users` (`name`,`id`) VALUES ('Bob',4);
      UNLOCK TABLES;
      CREATE TABLE `empty` (`id` int);
      """
    When it is parsed
    # The first line's ";" is in a string: its row comes before the next line is read
    Then what is found is [["created", "users", 4], ["rows", "users", 15], ["rows", "users", 15], ["rows", "users", 17], ["created", "empty", 19]]
    And the parsed values of "users" are [["1", "O'Brien; (x)", "1.10", "1", "2026-01-01 10:00:00", null], ["2", " Zoë ", null, "0", null, "ab"], ["3", "a\nb", "-5", "0", null, "0xFF"], ["Bob", "4"]]
    And the parsed columns of "users" are [["id", "name", "balance", "is_admin", "created", "photo"], ["id", "name", "balance", "is_admin", "created", "photo"], ["name", "id"]]
    And the fields of "users" are [["id", "integer", "int(11)", false, true], ["name", "text", "varchar(255)", true, false], ["balance", "decimal", "decimal(10,2)", true, false], ["is_admin", "boolean", "tinyint(1)", false, false], ["created", "datetime", "datetime", true, false], ["photo", "binary", "blob", true, false]]
    And the fields of "empty" are [["id", "integer", "int", true, false]]
    And there are no notes
    And the dialect is "mysql"
    And a backslash in a string is an escape

  Scenario: A Postgres dump
    Given the dump, with ⇥ for a tab:
      """
      --
      -- PostgreSQL database dump
      --
      \restrict x
      SET client_encoding = 'UTF8';
      SET standard_conforming_strings = on;
      CREATE TABLE public.users (
          id bigint NOT NULL,
          tags text[],
          data jsonb DEFAULT '{}'::jsonb,
          seen timestamp with time zone
      );
      COPY public.users (id, tags, data, seen) FROM stdin;
      1⇥{a,b}⇥{"k": "a\\nb"}⇥2026-01-01 00:00:00+00
      2⇥\N⇥\N⇥\N
      3⇥x\ty
      \.
      INSERT INTO public.users VALUES (4, NULL, '{"p": "C:\dir\"}'::jsonb, now());
      CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql;
      ALTER TABLE ONLY public.users ADD CONSTRAINT users_pkey PRIMARY KEY (id);
      """
    When it is parsed
    Then what is found is [["created", "public.users", 7], ["rows", "public.users", 14], ["rows", "public.users", 15], ["rows", "public.users", 16], ["rows", "public.users", 18]]
    And the parsed values of "public.users" are [["1", "{a,b}", "{\"k\": \"a\\nb\"}", "2026-01-01 00:00:00+00"], ["2", null, null, null], ["3", "x\ty"], ["4", null, "{\"p\": \"C:\\dir\\\"}", "now()"]]
    And the fields of "public.users" are [["id", "integer", "bigint", false, false], ["tags", "list", "text[]", true, false], ["data", "object", "jsonb", true, false], ["seen", "datetime", "timestamp with time zone", true, false]]
    And there are no notes
    And the dialect is "postgres"
    And a backslash in a string is not an escape

  Scenario: A SQLite dump: no escapes, and line breaks in strings by functions
    Given the dump:
      """
      PRAGMA foreign_keys=OFF;
      BEGIN TRANSACTION;
      CREATE TABLE files(id INTEGER PRIMARY KEY, path TEXT, note TEXT);
      INSERT INTO files VALUES(1,'C:\new\','it''s; here');
      INSERT INTO files VALUES(2,'\\srv\t',replace(replace('a\r\nb ''c''','\r',char(13)),'\n',char(10)));
      INSERT INTO files VALUES(3,NULL,unistr('a\u000ab\\c'));
      DELETE FROM sqlite_sequence;
      COMMIT;
      """
    When it is parsed
    Then the parsed values of "files" are [["1", "C:\\new\\", "it's; here"], ["2", "\\\\srv\\t", "a\r\nb 'c'"], ["3", null, "a\nb\\c"]]
    And the fields of "files" are [["id", "integer", "INTEGER", false, true], ["path", "text", "TEXT", true, false], ["note", "text", "TEXT", true, false]]
    And there are no notes
    And the dialect is "sqlite"

  Scenario: A SQL Server script: batches by GO, statements without ";"
    Given the dump:
      """
      USE [shop]
      GO
      /****** Object:  Table [dbo].[Users]    Script Date: 01/02/2020 10:00:00 ******/
      SET ANSI_NULLS ON
      GO
      CREATE TABLE [dbo].[Users](
        [Id] [int] IDENTITY(1,1) NOT NULL,
        [Name] [nvarchar](50) NULL,
        [Folder] [nvarchar](max) NULL,
       CONSTRAINT [PK_Users] PRIMARY KEY CLUSTERED
      (
        [Id] ASC
      )WITH (PAD_INDEX = OFF) ON [PRIMARY]
      ) ON [PRIMARY]
      GO
      CREATE PROCEDURE [dbo].[AddUser] @name nvarchar(50)
      AS
      BEGIN
        SET NOCOUNT ON
        INSERT INTO [dbo].[Users] ([Name]) VALUES (@name);
      END
      GO
      SET IDENTITY_INSERT [dbo].[Users] ON

      INSERT [dbo].[Users] ([Id], [Name], [Folder]) VALUES (1, N'Ann', N'C:\ann\')
      INSERT [dbo].[Users] ([Id], [Name], [Folder]) VALUES (2, N'a
      GO
      SET b; c', NULL)
      GO
      INSERT [dbo].[Users] ([Id], [Name], [Folder])
      VALUES (3, N'Иван', N'x'),
             (4, N'O''Brien', N'y')
      SET IDENTITY_INSERT [dbo].[Users] OFF
      GO
      """
    When it is parsed
    Then what is found is [["created", "shop.dbo.Users", 6], ["rows", "shop.dbo.Users", 25], ["rows", "shop.dbo.Users", 26], ["rows", "shop.dbo.Users", 30]]
    And the parsed values of "shop.dbo.Users" are [["1", "Ann", "C:\\ann\\"], ["2", "a\nGO\nSET b; c", null], ["3", "Иван", "x"], ["4", "O'Brien", "y"]]
    And the parsed columns of "shop.dbo.Users" are [["Id", "Name", "Folder"], ["Id", "Name", "Folder"], ["Id", "Name", "Folder"]]
    And the fields of "shop.dbo.Users" are [["Id", "integer", "int", false, true], ["Name", "text", "nvarchar(50)", true, false], ["Folder", "text", "nvarchar(max)", true, false]]
    And there are no notes
    And the dialect is "mssql"

  Scenario: The same table in two databases
    Given the dump:
      """
      -- MySQL dump
      USE `a`;
      CREATE TABLE `users` (`id` int);
      INSERT INTO `users` VALUES (1);
      USE `b`;
      CREATE TABLE `users` (`name` text);
      INSERT INTO `users` VALUES ('x');
      INSERT INTO `a`.`users` VALUES (2);
      """
    When it is parsed
    Then the parsed values are {"a.users": [["1"], ["2"]], "b.users": [["x"]]}
    And the parsed columns of "a.users" are [["id"], ["id"]]
    And the parsed columns of "b.users" are [["name"]]

  Scenario: Columns in another case and order than CREATE TABLE has them
    Given the dump:
      """
      CREATE TABLE t (id int, userName text);
      INSERT INTO t (USERNAME, ID) VALUES ('x', 1);
      """
    When it is parsed
    Then the parsed columns of "t" are [["userName", "id"]]
    And the parsed values of "t" are [["x", "1"]]

  Scenario: Rows with fewer or more values than columns are given as they are
    Given the dump:
      """
      INSERT INTO t (a, b) VALUES (1), (1, 2), (1, 2, 3, NULL);
      """
    When it is parsed
    Then the parsed columns of "t" are [["a", "b"]]
    And the parsed values of "t" are [["1"], ["1", "2"], ["1", "2", "3", null]]
    And there are no notes

  Scenario: No names for the columns
    Given the dump holding "INSERT INTO t VALUES (1,'x');"
    When it is parsed
    Then the parsed columns of "t" are [["column_1", "column_2"]]
    And the parsed values of "t" are [["1", "x"]]

  Scenario: Broken rows and what is never run
    Given the dump:
      """
      -- MySQL dump
      INSERT INTO `t` (`a`,`b`) VALUES (1,'x'),(2,'O'Brien'),(3,'y');
      UPDATE `t` SET `a` = 5;
      INSERT INTO `t` (`a`,`b`) VALUES (4,'never closed);
      INSERT INTO `t` (`a`,`b`) VALUES (5,'z');
      """
    When it is parsed
    Then the parsed values of "t" are [["1", "x"], ["2", "O'Brien"], ["3", "y"], ["5", "z"]]
    And the notes are [["quotes", 2, "a quote in a value that isn't escaped, kept", "O'Brien", []], ["skipped", 3, "never run, so what it changes is not in the rows", "UPDATE `t` SET `a` = 5", null], ["broken", 4, "dropped: a row that can't be read", "(4,'never closed)", null]]
    And what is found is [["rows", "t", 2], ["rows", "t", 5]]

  Scenario: Rows come as they are read, also of statements without ";"
    Then the rows of 999 INSERTs without ";" come one by one, each by the line after its own
