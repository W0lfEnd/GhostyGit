import com.sun.tools.attach.VirtualMachine;
import java.awt.*;
import java.awt.event.*;
import java.lang.instrument.Instrumentation;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import javax.swing.*;
import javax.swing.tree.TreePath;

public class ReferenceUiProbe {
  public static void main(String[] args) throws Exception {
    VirtualMachine vm = VirtualMachine.attach(args[0]);
    try { vm.loadAgent(args[1], args[2]); }
    finally { vm.detach(); }
  }

  public static void agentmain(String argument, Instrumentation unused) {
    String[] args = argument.split("\\|", 3);
    if(args[0].equals("save-lifecycle")) {
      try {
        Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
        Class.forName("com.intellij.openapi.application.Application").getMethod("invokeLater",Runnable.class).invoke(app,(Runnable)()-> {
          try {
            Class.forName("com.intellij.openapi.application.WriteIntentReadAction").getMethod("run",Runnable.class).invoke(null,(Runnable)()->{
              try { saveLifecycle(args[1]); } catch(Throwable error) { write(args[1],describeError(error)); }
            });
          } catch(Throwable error) { write(args[1],describeError(error)); }
        });
      } catch(Throwable error) { write(args[1],describeError(error)); }
      return;
    }
    if(args[0].equals("file-conflict-history")||args[0].equals("diff-history-open")||args[0].equals("diff-history-close")||args[0].equals("diff-history-oracle")) {
      try {
        Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
        Class<?> appType=Class.forName("com.intellij.openapi.application.Application");
        Runnable invoke=()-> {
          try {
            if(args[0].equals("diff-history-oracle")){write(args[1],diffHistoryOracle());return;}
            Timer timer=new Timer(900,event->{try{write(args[1],snapshot());}catch(Throwable error){write(args[1],describeError(error));}});
            timer.setRepeats(false);timer.start();
            if(args[0].equals("file-conflict-history")){showFileConflict(args[0]);return;}
            String label=args[0].equals("diff-history-open")?"Show Difference":"Save Memory Content";
            for(Window window:Window.getWindows())if(window.isShowing()&&window instanceof Dialog) {
              JButton button=findButton(window,label);if(button!=null){button.doClick();return;}
            }
            throw new IllegalStateException("The mapped diff button is unavailable: "+label);
          }catch(Throwable error){write(args[1],describeError(error));}
        };
        if(args[0].equals("file-conflict-history"))appType.getMethod("invokeLater",Runnable.class).invoke(app,invoke);
        else SwingUtilities.invokeLater(()->{try{
          Class<?> modalityType=Class.forName("com.intellij.openapi.application.ModalityState");
          appType.getMethod("invokeLater",Runnable.class,modalityType).invoke(app,invoke,modalityType.getMethod("current").invoke(null));
        }catch(Throwable error){write(args[1],describeError(error));}});
      }catch(Throwable error){write(args[1],describeError(error));}
      return;
    }
    if(args[0].equals("undo-typing-oracle")||args[0].equals("indent-oracle")||args[0].equals("caret-oracle")||args[0].equals("focused-undo-oracle")||args[0].equals("diff-history-oracle")||args[0].equals("long-history-oracle")||args[0].equals("editor-mapping-oracle")||args[0].equals("navigation-oracle")) {
      try {
        Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
        Class.forName("com.intellij.openapi.application.Application").getMethod("invokeLater",Runnable.class).invoke(app,(Runnable)()-> {
          try { write(args[1],args[0].equals("editor-mapping-oracle")?editorMappingOracle():args[0].equals("diff-history-oracle")?diffHistoryOracle():undoTypingOracle(args[0])); }
          catch(Throwable error) { write(args[1],describeError(error)); }
        });
      }catch(Exception error){write(args[1],describeError(error));}
      return;
    }
    SwingUtilities.invokeLater(() -> {
      try {
        if(args[0].equals("welcome")) {
          for(Window welcome:Window.getWindows()) {
            if(!welcome.isShowing()||!welcome.getClass().getName().contains("WelcomeFrame"))continue;
            var bitmap=new java.awt.image.BufferedImage(welcome.getWidth(),welcome.getHeight(),java.awt.image.BufferedImage.TYPE_INT_RGB);
            var graphics=bitmap.createGraphics();
            try{welcome.printAll(graphics);}finally{graphics.dispose();}
            javax.imageio.ImageIO.write(bitmap,"png",new java.io.File(args[1]+".png"));
            StringBuilder output=new StringBuilder(snapshot());labels(welcome,output);
            write(args[1],output.toString());return;
          }
          throw new IllegalStateException("The welcome frame is unavailable.");
        }
        if(args[0].equals("range-marker-oracle")) {
          write(args[1], rangeMarkerOracle());
          return;
        }
        if(args[0].equals("syntax-rust-oracle")) {
          write(args[1], syntaxRustOracle(args[2]));
          return;
        }
        if (args[0].equals("open-commit-message")) {
          JMenuItem edit = findItem("Edit Commit Message");
          if (edit != null && edit.isEnabled()) {
            edit.doClick();
          } else {
            // The headless desktop can lack the focus context of a log popup.
            MenuSelectionManager.defaultManager().clearSelectedPath();
            openHeadCommitMessage();
          }
          Timer capture = new Timer(200, null);
          int[] attempts = {0};
          capture.addActionListener(event -> {
            try {
              Dialog dialog = editCommitMessageDialog();
              if (dialog == null && ++attempts[0] < 25) return;
              capture.stop();
              if (dialog == null) throw new IllegalStateException("Edit Commit Message did not open.");
              var bitmap = new java.awt.image.BufferedImage(
                dialog.getWidth(), dialog.getHeight(), java.awt.image.BufferedImage.TYPE_INT_RGB);
              var graphics = bitmap.createGraphics();
              try { dialog.printAll(graphics); } finally { graphics.dispose(); }
              javax.imageio.ImageIO.write(bitmap, "png", new java.io.File(args[1] + ".png"));
              StringBuilder report = new StringBuilder(snapshot());
              report.append("REWORD modal=").append(dialog.isModal())
                .append(" resizable=").append(dialog.isResizable())
                .append(" minimum=").append(dialog.getMinimumSize()).append('\n');
              labels(dialog, report);
              write(args[1], report.toString());
            } catch (Throwable error) {
              capture.stop();
              write(args[1], describeError(error));
            }
          });
          capture.start();
          return;
        }
        Timer timer = new Timer(900, event -> {
          try {
            if (Files.exists(Paths.get(args[1])) && Files.readString(Paths.get(args[1])).startsWith("ERROR ")) return;
            write(args[1], snapshot());
          }
          catch (Throwable error) { write(args[1], describeError(error)); }
        });
        timer.setRepeats(false);
        timer.start();
        if (args[0].equals("popup-commit")) {
          javax.swing.JTable table=null;
          for(Window w:Window.getWindows()) if(w.isShowing()) {table=findLogTable(w);if(table!=null)break;}
          if(table==null) {
            Class<?> pt=Class.forName("com.intellij.openapi.project.Project");
            Object pm=Class.forName("com.intellij.openapi.project.ProjectManager").getMethod("getInstance").invoke(null);
            Object project=java.lang.reflect.Array.get(pm.getClass().getMethod("getOpenProjects").invoke(pm),0);
            Class<?> ft=Class.forName("com.intellij.openapi.fileEditor.FileEditorManager");Object fm=ft.getMethod("getInstance",pt).invoke(null,project);
            Object files=ft.getMethod("getOpenFiles").invoke(fm);
            for(int i=0;i<java.lang.reflect.Array.getLength(files);i++) {
              Object f=java.lang.reflect.Array.get(files,i);
              if(f.getClass().getName().contains("VcsLogFile")){ft.getMethod("openFile",Class.forName("com.intellij.openapi.vfs.VirtualFile"),boolean.class).invoke(fm,f,true);break;}
            }
            Class<?> logType=runtimeClass("com.intellij.vcs.log.impl.VcsProjectLog");
            Object log=pt.getMethod("getService",Class.class).invoke(project,logType);
            Object filters=runtimeClass("com.intellij.vcs.log.visible.filters.VcsLogFilterObject").getField("EMPTY_COLLECTION").get(null);
            logType.getMethod("openLogTab",runtimeClass("com.intellij.vcs.log.VcsLogFilterCollection")).invoke(log,filters);
            Timer again=new Timer(7000,e->{try {
              javax.swing.JTable t=null;for(Window w:Window.getWindows())if(w.isShowing()){t=findLogTable(w);if(t!=null)break;}
              if(t==null)throw new IllegalStateException("The commit log remains unavailable: "+snapshot());
              openCommitPopup(t,args[1]);
            }catch(Throwable error){write(args[1],describeError(error));}});again.setRepeats(false);again.start();timer.stop();return;
          }
          if(table.getRowCount()==0)throw new IllegalStateException("The commit log is empty.");
          timer.stop();openCommitPopup(table,args[1]);
          return;
        }
        if (args[0].equals("popup") || args[0].equals("popup-rollback") || args[0].startsWith("popup-copy")) {
          JTree tree = findChangesTree();
          if (tree == null) throw new IllegalStateException("The Changes tree is not visible.");
          int row = Math.min(1, tree.getRowCount() - 1);
          tree.setSelectionRow(row);
          if (args[0].equals("popup-copy-multiple")) tree.setSelectionInterval(1, tree.getRowCount() - 1);
          Rectangle bounds = tree.getRowBounds(row);
          int x = Math.min(100, tree.getWidth() - 1), y = bounds.y + bounds.height / 2;
          tree.dispatchEvent(new MouseEvent(tree, MouseEvent.MOUSE_PRESSED, System.currentTimeMillis(), InputEvent.BUTTON3_DOWN_MASK, x, y, 1, false, MouseEvent.BUTTON3));
          tree.dispatchEvent(new MouseEvent(tree, MouseEvent.MOUSE_RELEASED, System.currentTimeMillis(), 0, x, y, 1, true, MouseEvent.BUTTON3));
          if (args[0].equals("popup-rollback") || args[0].startsWith("popup-copy")) {
            Timer open = new Timer(350, event -> {
              JMenuItem item = findItem(args[0].startsWith("popup-copy") ? "Copy Path/Reference" : "Rollback");
              if (item == null) write(args[1], "ERROR The requested menu item is not visible.");
              else item.doClick();
            });
            open.setRepeats(false);
            open.start();
          }
          if (args[0].equals("popup-copy-search")) {
            Timer search = new Timer(650, event -> {
              try {
                boolean found = false;
                for (Object popup : shownPopups()) {
                  if (popup.getClass().getName().contains("CopyReferencePopup")) {
                    found = true;
                    Object speed = popup.getClass().getMethod("getSpeedSearch").invoke(popup);
                    for (char character : "repo".toCharArray()) {
                      speed.getClass().getMethod("processKeyEvent", KeyEvent.class).invoke(speed, new KeyEvent(tree, KeyEvent.KEY_TYPED, System.currentTimeMillis(), 0, KeyEvent.VK_UNDEFINED, character));
                    }
                  }
                }
                if (!found) throw new IllegalStateException("The Copy popup is not visible.");
              } catch (ReflectiveOperationException error) { write(args[1], "ERROR " + error); }
            });
            search.setRepeats(false);
            search.start();
          }
        } else if (args[0].equals("close-commit-message")) {
          Dialog dialog = editCommitMessageDialog();
          JButton cancel = dialog == null ? null : findButton(dialog, "Cancel");
          if (cancel == null) throw new IllegalStateException("Commit message Cancel is unavailable.");
          cancel.doClick();
        } else if (args[0].equals("cancel-reference-open")) {
          for(Window window:Window.getWindows())if(window.isShowing()&&window instanceof Dialog&&((Dialog)window).getTitle().startsWith("Trust and Open Project 'push-fixture'")) {
            JButton cancel=findButton(window,"Don't Open");if(cancel==null)throw new IllegalStateException("The fixture cancel button is unavailable.");cancel.doClick();return;
          }
          throw new IllegalStateException("The isolated fixture trust dialog is unavailable.");
        } else if (args[0].equals("trust-reference") || args[0].equals("preview-reference")) {
          for(Window window:Window.getWindows())if(window.isShowing()&&window instanceof Dialog&&((Dialog)window).getTitle().startsWith("Trust and Open Project 'push-fixture'")) {
            if(!disableDefenderOption(window))throw new IllegalStateException("The Defender option was not found.");
            JButton trust=findButton(window,args[0].equals("preview-reference")?"Preview in Safe Mode":"Trust Project");if(trust==null)throw new IllegalStateException("The fixture open button is unavailable.");trust.doClick();return;
          }
          throw new IllegalStateException("The isolated fixture trust dialog is unavailable.");
        } else if (args[0].equals("close-start-failed")) {
          for(Window window:Window.getWindows())if(window.isShowing()&&window instanceof Dialog&&((Dialog)window).getTitle().equals("Start Failed")) {
            JButton close=findButton(window,"Close");if(close==null)throw new IllegalStateException("The startup Close button is unavailable.");close.doClick();return;
          }
          throw new IllegalStateException("The startup error is unavailable.");
        } else if (args[0].equals("exit-reference")) {
          Class<?> files=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
          Object manager=files.getMethod("getInstance").invoke(null);
          if(java.lang.reflect.Array.getLength(files.getMethod("getUnsavedDocuments").invoke(manager))!=0) throw new IllegalStateException("The reference contains unsaved documents.");
          Timer close=new Timer(1500,event->{try {
            Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
            Class.forName("com.intellij.openapi.application.ex.ApplicationEx").getMethod("exit",boolean.class,boolean.class).invoke(app,false,true);
          }catch(ReflectiveOperationException error){write(args[1],"ERROR "+error);}});
          close.setRepeats(false);close.start();
        } else if (args[0].equals("toggle-align-menu") || args[0].equals("toggle-collapse-menu") || args[0].equals("toggle-sync-menu")) {
          String label=args[0].equals("toggle-align-menu")?"Align Changes In Side-by-Side Diff":args[0].equals("toggle-collapse-menu")?"Collapse Unchanged Fragments":"Synchronize Scrolling";
          JMenuItem item=findItem(label);
          if(item==null)throw new IllegalStateException("The requested diff mode is unavailable: "+label);
          item.doClick();
        } else if (args[0].equals("file-conflict") || args[0].equals("file-conflict-scroll") || args[0].equals("file-conflict-transfer") || args[0].equals("file-conflict-eof") || args[0].equals("file-conflict-history")) {
          showFileConflict(args[0]);
        } else if (args[0].equals("resize-file-conflict-diff")) {
          for (Window window : Window.getWindows()) {
            if (window.isShowing() && window instanceof Dialog && ((Dialog)window).getTitle().startsWith("File Cache Conflict ")) {
              window.setBounds(742, 100, 796, 398);
            }
          }
        } else if (args[0].equals("accept-first-diff") || args[0].equals("append-first-diff")) {
          applyConflict(args[0].equals("append-first-diff"));
        } else if (args[0].startsWith("conflict-popup-")) {
          popupConflict(args[0].endsWith("right"), args[0].contains("-all-"));
        } else if (args[0].equals("accept-conflict-menu")) {
          JMenuItem item=findItem("Accept");
          if(item==null)throw new IllegalStateException("The Accept menu item is unavailable.");
          item.doClick();
        } else if (args[0].equals("scroll-diff-right") || args[0].equals("scroll-diff-left")) {
          scrollConflict(args[0].equals("scroll-diff-right"), args[0].equals("scroll-diff-right") ? 160 : 60);
        } else if(args[0].equals("scroll-diff-top")) {
          scrollConflict(false,0);
        } else if(args[0].equals("expand-conflict-fold-left")) {
          expandConflictFold();
        } else if (args[0].equals("file-conflict-diff") || args[0].equals("close-file-conflict") || args[0].equals("file-conflict-save-memory")) {
          String label = args[0].equals("file-conflict-diff") ? "Show Difference" : args[0].equals("file-conflict-save-memory") ? "Save Memory Content" : "Keep Memory Changes";
          JButton button = null;
          for (Window window : Window.getWindows()) {
            if (window.isShowing() && window instanceof Dialog && (((Dialog)window).getTitle().equals("Memory/Disk Conflict") || ((Dialog)window).getTitle().startsWith("File Cache Conflict"))) {
              button = findButton(window, label);
            }
          }
          if (button == null) throw new IllegalStateException("The file conflict button is not visible: " + label);
          button.doClick();
        } else if (args[0].equals("rollback")) {
          JMenuItem item = findItem("Rollback");
          if (item == null) throw new IllegalStateException("The Rollback menu item is not visible.");
          item.doClick();
        } else if (args[0].equals("close-rollback")) {
          for (Window window : Window.getWindows()) {
            if (window.isShowing() && window instanceof Dialog && ((Dialog)window).getTitle().contains("Rollback")) {
              JButton close = findButton(window, "Close");
              if (close == null) throw new IllegalStateException("The Rollback Close button is not visible.");
              close.doClick();
            }
          }
        } else if (args[0].equals("dismiss")) {
          Class<?> popupType = Class.forName("com.intellij.ui.popup.AbstractPopup");
          for (Object popup : shownPopups()) popupType.getMethod("cancel").invoke(popup);
          MenuSelectionManager.defaultManager().clearSelectedPath();
        } else if (!args[0].equals("inventory")) {
          throw new IllegalArgumentException("Unknown reference probe mode.");
        }
      } catch (Throwable error) { write(args[1], describeError(error)); }
    });
  }

  private static void write(String path, String value) {
    try { Files.write(Paths.get(path), value.getBytes(StandardCharsets.UTF_8)); }
    catch (Exception error) { throw new IllegalStateException(error); }
  }

  private static String[][] indentCases() {
    return new String[][] {
      {"word","ab cd","S:1,4","K:Tab"},
      {"word-reversed","ab cd","S:4,1","K:Tab"},
      {"partial-from-start","ab cd","S:0,2","K:Tab"},
      {"line-start-partial-last","one\ntwo\nthree","S:0,6","K:Tab"},
      {"repeated-reversed","one\ntwo","S:all,0","K:Tab","K:Tab"},
      {"partial-lines","one\n  two\nthree","S:1,8","K:Tab"},
      {"line-boundaries","one\ntwo\nthree","S:0,8","K:Tab"},
      {"line-boundaries-reversed","one\ntwo\nthree","S:8,0","K:Tab"},
      {"blank-lines","one\n\n two\n","S:0,all","K:Tab"},
      {"white-selection","a \n \tb","S:1,5","K:Tab"},
      {"white-reversed","a \n \tb","S:5,1","K:Tab"},
      {"spaces-selection","  abc","S:0,2","K:Tab"},
      {"newline-selection","one\ntwo","S:3,4","K:Tab"},
      {"shift-caret","      abc","K:ShiftTab"},
      {"shift-no-indent","abc","K:ShiftTab"},
      {"shift-prefix","      abc","S:2,2","K:ShiftTab"},
      {"shift-white-line","      ","S:2,2","K:ShiftTab"},
      {"mixed-indent","\t a\n \tb\n","S:0,all","K:Tab"},
      {"mixed-unindent","\t a\n \tb","S:0,all","K:ShiftTab"},
      {"partial-prefix","  one\n    two","S:1,8","K:Tab"},
      {"repeated-indent","one\ntwo","S:0,all","K:Tab","K:Tab"},
      {"repeated-unindent","        one\n        two","S:0,all","K:ShiftTab","K:ShiftTab"},
      {"unicode","α\n  β\nγ","S:0,all","K:Tab"},
      {"empty-unindent","","K:ShiftTab"},
      {"tab-column","\tx","S:1,1","K:Tab"},
      {"tab-after-emoji","😀","K:Tab"},
      {"tab-after-combining","á","K:Tab"},
      {"tab-after-wide","界","K:Tab"},
      {"unicode-white-selection","a b","S:1,2","K:Tab"},
      {"shift-tab-prefix","\t\tabc","S:1,1","K:ShiftTab"},
      {"shift-white-selection","      ","S:0,all","K:ShiftTab"},
      {"shift-caret-in-prefix","      abc","S:5,5","K:ShiftTab"}
    };
  }

  private static void saveLifecycle(String output) throws Exception {
    Class<?> projectType=Class.forName("com.intellij.openapi.project.Project");
    Class<?> projectsType=Class.forName("com.intellij.openapi.project.ProjectManager");
    Object project=java.lang.reflect.Array.get(projectsType.getMethod("getOpenProjects").invoke(projectsType.getMethod("getInstance").invoke(null)),0);
    if(!"push-fixture".equals(projectType.getMethod("getName").invoke(project)))throw new IllegalStateException("The save project is not the workspace fixture.");
    Path directory=Paths.get((String)projectType.getMethod("getBasePath").invoke(project)).resolve("rustgit-save-"+java.util.UUID.randomUUID());
    Files.createDirectory(directory);
    Class<?> settingsType=Class.forName("com.intellij.ide.GeneralSettings");
    Object settings=settingsType.getMethod("getInstance").invoke(null);
    StringBuilder result=new StringBuilder();
    result.append("SETTINGS\tdeactivate=").append(settingsType.getMethod("isSaveOnFrameDeactivation").invoke(settings));
    result.append("\tidle=").append(settingsType.getMethod("isAutoSaveIfInactive").invoke(settings));
    result.append("\ttimeout=").append(settingsType.getMethod("getInactiveTimeout").invoke(settings)).append('\n');
    Object keymaps=Class.forName("com.intellij.openapi.keymap.KeymapManager").getMethod("getInstance").invoke(null);
    Object keymap=Class.forName("com.intellij.openapi.keymap.KeymapManager").getMethod("getActiveKeymap").invoke(keymaps);
    result.append("CTRL_S\t").append(java.util.Arrays.toString((String[])Class.forName("com.intellij.openapi.keymap.Keymap").getMethod("getActionIds",KeyStroke.class).invoke(keymap,KeyStroke.getKeyStroke("control S")))).append('\n');
    Class<?> managerType=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
    Object manager=managerType.getMethod("getInstance").invoke(null);
    Class<?> virtualType=Class.forName("com.intellij.openapi.vfs.VirtualFile");
    Object fileManager=Class.forName("com.intellij.openapi.fileEditor.FileEditorManager").getMethod("getInstance",projectType).invoke(null,project);
    Object[] context={project,manager,fileManager,null,null,null,null,directory,settings,result,output,0};
    Object filesystem=Class.forName("com.intellij.openapi.vfs.LocalFileSystem").getMethod("getInstance").invoke(null);
    for(int i=0;i<2;i++) {
      Path path=directory.resolve(i==0?"first.txt":"second.txt");Files.writeString(path,"original\n");
      Object file=Class.forName("com.intellij.openapi.vfs.LocalFileSystem").getMethod("refreshAndFindFileByIoFile",java.io.File.class).invoke(filesystem,path.toFile());
      if(file==null)throw new IllegalStateException("The save file is unavailable.");
      context[3+i]=file;
      context[5+i]=managerType.getMethod("getDocument",virtualType).invoke(manager,file);
      Class.forName("com.intellij.openapi.fileEditor.FileEditorManager").getMethod("openFile",virtualType,boolean.class).invoke(fileManager,file,true);
    }
    // SaveAndSyncHandlerImpl registers activation listeners after 15 seconds.
    Class.forName("com.intellij.ide.SaveAndSyncHandler").getMethod("getInstance").invoke(null);
    Timer warmup=new Timer(17000,event->{try {
      Class.forName("com.intellij.openapi.application.WriteIntentReadAction").getMethod("run",Runnable.class).invoke(null,(Runnable)()->saveLifecycleStep(context,0));
    }catch(Throwable error){write(output,describeError(error));}});
    warmup.setRepeats(false);warmup.start();
  }

  private static void saveLifecycleChange(Object[] c,String first,String second) throws Exception {
    Runnable change=()->{try {
      Class<?> document=Class.forName("com.intellij.openapi.editor.Document");
      document.getMethod("setText",CharSequence.class).invoke(c[5],first);
      document.getMethod("setText",CharSequence.class).invoke(c[6],second);
    }catch(Exception error){throw new IllegalStateException(error);}};
    Class.forName("com.intellij.openapi.command.WriteCommandAction").getMethod("runWriteCommandAction",Class.forName("com.intellij.openapi.project.Project"),Runnable.class).invoke(null,c[0],change);
  }

  private static void saveLifecycleState(Object[] c,String phase) throws Exception {
    StringBuilder result=(StringBuilder)c[9];
    for(int i=0;i<2;i++) {
      Object document=c[5+i];
      String memory=(String)Class.forName("com.intellij.openapi.editor.Document").getMethod("getText").invoke(document);
      String disk=Files.readString(((Path)c[7]).resolve(i==0?"first.txt":"second.txt"));
      boolean dirty=(boolean)Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager").getMethod("isDocumentUnsaved",Class.forName("com.intellij.openapi.editor.Document")).invoke(c[1],document);
      boolean open=(boolean)Class.forName("com.intellij.openapi.fileEditor.FileEditorManager").getMethod("isFileOpen",Class.forName("com.intellij.openapi.vfs.VirtualFile")).invoke(c[2],c[3+i]);
      result.append(phase).append('\t').append(i).append('\t').append(java.util.Base64.getEncoder().encodeToString(memory.getBytes(StandardCharsets.UTF_8)));
      result.append('\t').append(java.util.Base64.getEncoder().encodeToString(disk.getBytes(StandardCharsets.UTF_8))).append('\t').append(dirty).append('\t').append(open).append('\n');
      if(open) {
        Object editors=Class.forName("com.intellij.openapi.fileEditor.FileEditorManager").getMethod("getAllEditors",Class.forName("com.intellij.openapi.vfs.VirtualFile")).invoke(c[2],c[3+i]);
        for(int e=0;e<java.lang.reflect.Array.getLength(editors);e++) {
          Object fileEditor=java.lang.reflect.Array.get(editors,e);
          if(!Class.forName("com.intellij.openapi.fileEditor.TextEditor").isInstance(fileEditor))continue;
          Object editor=Class.forName("com.intellij.openapi.fileEditor.TextEditor").getMethod("getEditor").invoke(fileEditor);
          Object caret=Class.forName("com.intellij.openapi.editor.Editor").getMethod("getCaretModel").invoke(editor);
          Object selection=Class.forName("com.intellij.openapi.editor.Editor").getMethod("getSelectionModel").invoke(editor);
          result.append("# VIEW\t").append(phase).append('\t').append(i).append('\t').append(Class.forName("com.intellij.openapi.editor.CaretModel").getMethod("getOffset").invoke(caret));
          for(String field:new String[]{"getSelectionStart","getSelectionEnd"})result.append('\t').append(Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod(field).invoke(selection));
          result.append('\n');break;
        }
      }
    }
  }

  private static void saveLifecycleDeactivate() throws Exception {
    Class<?> appType=Class.forName("com.intellij.openapi.application.Application");
    Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
    Object bus=appType.getMethod("getMessageBus").invoke(app);
    Class<?> listenerType=Class.forName("com.intellij.openapi.application.ApplicationActivationListener");
    Object topic=listenerType.getField("TOPIC").get(null);
    Object listener=Class.forName("com.intellij.util.messages.MessageBus").getMethod("syncPublisher",Class.forName("com.intellij.util.messages.Topic")).invoke(bus,topic);
    Object frame=null;
    for(Window window:Window.getWindows())if(window.isShowing()&&Class.forName("com.intellij.openapi.wm.IdeFrame").isInstance(window)){frame=window;break;}
    if(frame==null)throw new IllegalStateException("The reference frame is unavailable.");
    listenerType.getMethod("applicationDeactivated",Class.forName("com.intellij.openapi.wm.IdeFrame")).invoke(listener,frame);
  }

  private static void saveLifecycleStep(Object[] c,int step) {
    try {
      Class<?> managerType=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
      Class<?> fileManagerType=Class.forName("com.intellij.openapi.fileEditor.FileEditorManager");
      Class<?> virtualType=Class.forName("com.intellij.openapi.vfs.VirtualFile");
      if(step==2||step==3||step==5) {
        boolean complete=true;
        for(int i=0;i<2;i++) {
          String memory=(String)Class.forName("com.intellij.openapi.editor.Document").getMethod("getText").invoke(c[5+i]);
          String disk=Files.readString(((Path)c[7]).resolve(i==0?"first.txt":"second.txt"));
          complete&=memory.equals(disk);
        }
        if(!complete) {
          c[11]=(int)c[11]+1;
          if((int)c[11]>100)throw new IllegalStateException("The native save did not reach disk at step "+step);
          saveLifecycleLater(c,step,100);return;
        }
        c[11]=0;
      }
      switch(step) {
        case 0:
          saveLifecycleChange(c,"edited first\n","edited second\n");
          Object editors=fileManagerType.getMethod("getAllEditors",virtualType).invoke(c[2],c[3]);
          for(int e=0;e<java.lang.reflect.Array.getLength(editors);e++) {
            Object fileEditor=java.lang.reflect.Array.get(editors,e);
            if(!Class.forName("com.intellij.openapi.fileEditor.TextEditor").isInstance(fileEditor))continue;
            Object editor=Class.forName("com.intellij.openapi.fileEditor.TextEditor").getMethod("getEditor").invoke(fileEditor);
            Object caret=Class.forName("com.intellij.openapi.editor.Editor").getMethod("getCaretModel").invoke(editor);
            Class.forName("com.intellij.openapi.editor.CaretModel").getMethod("moveToOffset",int.class).invoke(caret,8);
            Object selection=Class.forName("com.intellij.openapi.editor.Editor").getMethod("getSelectionModel").invoke(editor);
            Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod("setSelection",int.class,int.class).invoke(selection,3,8);
            break;
          }
          saveLifecycleState(c,"edited");
          fileManagerType.getMethod("closeFile",virtualType).invoke(c[2],c[3]);
          saveLifecycleState(c,"closed");
          fileManagerType.getMethod("openFile",virtualType,boolean.class).invoke(c[2],c[3],true);
          break;
        case 1:
          saveLifecycleState(c,"reopened");
          managerType.getMethod("saveAllDocuments").invoke(c[1]);
          break;
        case 2:
          saveLifecycleState(c,"save-all");
          saveLifecycleChange(c,"deactivated first\n","deactivated second\n");
          saveLifecycleDeactivate();
          break;
        case 3:
          saveLifecycleState(c,"deactivated");
          Class.forName("com.intellij.ide.GeneralSettings").getMethod("setSaveOnFrameDeactivation",boolean.class).invoke(c[8],false);
          saveLifecycleChange(c,"disabled first\n","disabled second\n");
          saveLifecycleDeactivate();
          break;
        case 4:
          saveLifecycleState(c,"disabled");
          managerType.getMethod("saveAllDocuments").invoke(c[1]);
          break;
        case 5:
          saveLifecycleState(c,"explicit-disabled");
          Class.forName("com.intellij.ide.GeneralSettings").getMethod("setSaveOnFrameDeactivation",boolean.class).invoke(c[8],true);
          for(int i=0;i<2;i++)fileManagerType.getMethod("closeFile",virtualType).invoke(c[2],c[3+i]);
          write((String)c[10],c[9].toString());
          return;
      }
      saveLifecycleLater(c,step+1,1500);
    }catch(Throwable error) {
      try{Class.forName("com.intellij.ide.GeneralSettings").getMethod("setSaveOnFrameDeactivation",boolean.class).invoke(c[8],true);}catch(Exception ignored){}
      write((String)c[10],describeError(error));
    }
  }

  private static void saveLifecycleLater(Object[] c,int step,int delay) {
    Timer timer=new Timer(delay,event->{try {
      Class.forName("com.intellij.openapi.application.WriteIntentReadAction").getMethod("run",Runnable.class).invoke(null,(Runnable)()->saveLifecycleStep(c,step));
    }catch(Throwable error){write((String)c[10],describeError(error));}});timer.setRepeats(false);timer.start();
  }

  private static String[][] navigationCases() {
    return new String[][] {
      {"word-next","alpha beta gamma","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-previous","alpha beta gamma","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord"},
      {"word-punctuation","foo::bar.baz(x)+=y;","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-back-punctuation","foo::bar.baz(x)+=y;","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord"},
      {"word-identifiers","one_two camelCase HTTPServer $foo 42bar","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-braces","(foo){bar}[baz]=>end","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-strings","fn f(){let x=\"abc\";vec![x];}","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-unicode","Привіт café αβ 中文 😀 á end","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord"},
      {"word-lines","one  \n\n  two\nthree","S:0,0","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorNextWord","K:EditorPreviousWord","K:EditorPreviousWord","K:EditorPreviousWord"},
      {"word-select","alpha beta gamma","S:2,2","K:EditorNextWordWithSelection","K:EditorNextWordWithSelection","K:EditorPreviousWordWithSelection","K:EditorPreviousWordWithSelection","K:EditorNextWord"},
      {"word-reversed","alpha beta gamma","S:13,8","K:EditorPreviousWordWithSelection","K:EditorNextWordWithSelection","K:EditorPreviousWord","K:EditorNextWord"},
      {"word-boundary-selection","alpha beta","S:0,all","K:EditorNextWord","K:EditorNextWordWithSelection","S:all,0","K:EditorPreviousWord","K:EditorPreviousWordWithSelection"},
      {"home-indent","    alpha\n\tbeta","K:EditorLineStart","K:EditorLineStart","K:EditorLineStart","S:7,7","K:EditorLineStart","K:EditorLineStart","K:EditorLineStart"},
      {"home-blank","  alpha\n    \n\n  beta","S:12,12","K:EditorLineStart","K:EditorLineStart","K:EditorLineStart","S:13,13","K:EditorLineStart","K:EditorLineStart"},
      {"home-select","    alpha\n  beta","S:8,8","K:EditorLineStartWithSelection","K:EditorLineStartWithSelection","K:EditorLineStartWithSelection","K:EditorLineEndWithSelection","K:EditorLineEndWithSelection"},
      {"end-select","abc   \nxy","S:1,1","K:EditorLineEndWithSelection","K:EditorLineEndWithSelection","K:EditorLineStartWithSelection","K:EditorLineEnd"},
      {"vertical-column","abcdefgh\nx\nabcdefgh","S:6,6","K:EditorDown","K:EditorDown","K:EditorUp","K:EditorUp"},
      {"vertical-selection","abcdefgh\nx\nabcdefgh","S:6,6","K:EditorDownWithSelection","K:EditorDownWithSelection","K:EditorUpWithSelection","K:EditorUpWithSelection"},
      {"vertical-reset","abcdefgh\nx\nabcdefgh","S:6,6","K:EditorDown","K:EditorLeft","K:EditorDown","K:EditorUp","K:EditorLineEnd","K:EditorDown"},
      {"vertical-tabs","a\tbeta\nx\na\tbeta","S:4,4","K:EditorDown","K:EditorDown","K:EditorUpWithSelection","K:EditorUpWithSelection"},
      {"vertical-unicode","α😀áxyz\nq\nα😀áxyz","S:7,7","K:EditorDown","K:EditorDown","K:EditorUpWithSelection","K:EditorUpWithSelection"},
      {"vertical-edge","abc\ndef","S:2,2","K:EditorUp","K:EditorDown","K:EditorDown","K:EditorUpWithSelection","K:EditorUpWithSelection"},
      {"document-selection","one\ntwo\nthree","S:5,5","K:EditorTextStartWithSelection","K:EditorTextEndWithSelection","K:EditorTextStartWithSelection","K:EditorTextEnd"},
      {"delete-word-start","alpha beta  gamma","K:EditorDeleteToWordStart","K:EditorDeleteToWordStart","K:EditorDeleteToWordStart","U","U","U","R","R","R"},
      {"delete-word-end","alpha beta  gamma","S:0,0","K:EditorDeleteToWordEnd","K:EditorDeleteToWordEnd","K:EditorDeleteToWordEnd","K:EditorDeleteToWordEnd","U","U","U","U"},
      {"delete-selected-word","alpha beta gamma","S:4,10","K:EditorDeleteToWordStart","U","K:EditorDeleteToWordEnd","U"},
      {"delete-quotes","one \"two three\" next","S:4,4","K:EditorDeleteToWordEnd","U","S:15,15","K:EditorDeleteToWordStart","U"},
      {"delete-single-quote","one \"two\" next","S:4,4","K:EditorDeleteToWordEnd","U","S:10,10","K:EditorDeleteToWordStart","U"},
      {"delete-empty-quote","\"\"","S:0,0","K:EditorDeleteToWordEnd","U","S:2,2","K:EditorDeleteToWordStart","U"},
      {"delete-word-newline","one  \n  two\nthree","S:3,3","K:EditorDeleteToWordEnd","K:EditorDeleteToWordEnd","U","U","S:7,7","K:EditorDeleteToWordStart","U"}
    };
  }

  private static String[][] caretCases() {
    return new String[][] {
      {"typing-left","","T:abc","K:EditorLeft","U","U","R","R"},
      {"typing-selection","abcdef","S:2,4","T:XY","S:0,2","U","U","R"},
      {"reversed-selection","abcdef","S:4,2","T:XY","S:1,1","U","U","R","R"},
      {"noop-navigation","","T:abc","K:EditorLineEnd","U","R"},
      {"two-groups","","T:abc","K:EditorLeft","T:X","K:EditorLineStart","U","U","U","U","R","R","R","R"},
      {"selected-undo","abcdef","S:2,4","T:XY","U","R"},
      {"redo-moved","abcdef","S:2,4","T:XY","U","K:EditorLeft","R","R"},
      {"reversed-redo","abcdef","S:4,2","T:XY","U","S:0,1","R","R"},
      {"indent-moved","one\ntwo","S:0,all","K:Tab","S:1,1","U","U","R","R"},
      {"deletion-moved","abcdef","K:EditorBackSpace","K:EditorBackSpace","S:1,1","U","U","R","R"},
      {"unicode","αβγ","S:1,1","T:Ω","S:0,0","U","U","R","R"},
      {"multiline","one\ntwo","S:0,0","T:X","K:EditorDown","U","U","R","R"},
      {"transparent-typing","","T:abc","K:EditorLeft","U","R"},
      {"transparent-redo","abcdef","S:2,4","T:XY","U","K:EditorLeft","R"},
      {"transparent-indent","one\ntwo","S:0,all","K:Tab","S:1,1","U","R"},
      {"selection-direction","abcdef","S:2,4","K:Tab","S:8,6","U","U","R"},
      {"selection-same-caret","abcdef","S:2,2","T:X","S:0,3","U","U","R"},
      {"no-history","abc","S:0,2","U","R"}
    };
  }

  private static String[][] longCases() {
    return new String[][] {
      {"long-typing","","X:30000"},
      {"long-backspace","X:30000","N:EditorBackSpace:30000"},
      {"long-delete","X:30000","S:0,0","N:EditorDelete:30000"},
      {"long-mixed-delete","X:30000","S:15000,15000","N:DeletePair:15000"}
    };
  }

  private static String undoTypingOracle(String mode) throws Exception {
    boolean longOracle=mode.equals("long-history-oracle");
    boolean caretOracle=mode.equals("caret-oracle");
    boolean navigation=mode.equals("navigation-oracle");
    boolean indent=mode.equals("indent-oracle")||caretOracle;
    boolean focused=indent||mode.equals("focused-undo-oracle")||longOracle||navigation;
    String[][] cases={
      {"typing","","T:hello world"},
      {"punctuation","","T:one, two. three!"},
      {"unicode","","T:Привіт 😀 café"},
      {"left-right","","T:abc","K:EditorLeft","K:EditorRight","T:d"},
      {"left","","T:abc","K:EditorLeft","T:X"},
      {"home-noop","","T:abc","K:EditorLineEnd","T:d"},
      {"backspace","abcdef","K:EditorBackSpace","K:EditorBackSpace","K:EditorBackSpace"},
      {"delete","abcdef","K:EditorLineStart","K:EditorDelete","K:EditorDelete"},
      {"delete-direction","abcdef","K:EditorLeft","K:EditorBackSpace","K:EditorDelete"},
      {"typing-backspace","","T:abc","K:EditorBackSpace","K:EditorBackSpace","T:XY"},
      {"backspace-newline","ab\ncd","K:EditorBackSpace","K:EditorBackSpace","K:EditorBackSpace","K:EditorBackSpace"},
      {"delete-newline","ab\ncd","K:EditorLineStart","K:EditorUp","K:EditorLineStart","K:EditorDelete","K:EditorDelete","K:EditorDelete","K:EditorDelete"},
      {"enter","","T:ab","K:EditorEnter","K:EditorEnter","T:cd"},
      {"tab","","T:a","K:EditorTab","K:EditorTab","T:b"},
      {"selection","abcdef","K:EditorLeftWithSelection","K:EditorLeftWithSelection","T:XY","T:Z"},
      {"selected-delete","abcdef","K:EditorLeftWithSelection","K:EditorLeftWithSelection","K:EditorBackSpace","K:EditorBackSpace"}
    };
    if(indent)cases=indentCases();
    if(caretOracle)cases=caretCases();
    if(longOracle)cases=longCases();
    if(navigation) {
      String[][] plain=navigationCases();cases=new String[plain.length*2][];
      for(int i=0;i<plain.length;i++) {
        cases[i]=plain[i];cases[i+plain.length]=plain[i].clone();cases[i+plain.length][0]="rust-"+plain[i][0];
      }
    }
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.EditorFactory");
    Class<?> editorType=Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> docType=Class.forName("com.intellij.openapi.editor.Document");
    Class<?> caretType=Class.forName("com.intellij.openapi.editor.CaretModel");
    Class<?> contextType=Class.forName("com.intellij.openapi.actionSystem.DataContext");
    Class<?> managerType=Class.forName("com.intellij.openapi.editor.actionSystem.EditorActionManager");
    Class<?> typedType=Class.forName("com.intellij.openapi.editor.actionSystem.TypedAction");
    Class<?> undoType=Class.forName("com.intellij.openapi.command.undo.UndoManager");
    Class<?> fileEditorType=Class.forName("com.intellij.openapi.fileEditor.FileEditor");
    Class<?> providerType=Class.forName("com.intellij.openapi.fileEditor.impl.text.TextEditorProvider");
    Class<?> projectType=Class.forName("com.intellij.openapi.project.Project");
    Object projects=Class.forName("com.intellij.openapi.project.ProjectManager").getMethod("getOpenProjects").invoke(Class.forName("com.intellij.openapi.project.ProjectManager").getMethod("getInstance").invoke(null));
    if(java.lang.reflect.Array.getLength(projects)!=1)throw new IllegalStateException("The isolated undo fixture requires one project.");
    Object project=java.lang.reflect.Array.get(projects,0);
    if(!projectType.getMethod("getName").invoke(project).equals("push-fixture"))throw new IllegalStateException("The undo project is not the workspace fixture.");
    Object factory=factoryType.getMethod("getInstance").invoke(null);
    Object manager=managerType.getMethod("getInstance").invoke(null);
    Object typed=typedType.getMethod("getInstance").invoke(null);
    Object undo=undoType.getMethod("getInstance",projectType).invoke(null,project);
    Object provider=providerType.getMethod("getInstance").invoke(null);
    StringBuilder result=new StringBuilder("# Rebased 1.1.24 native editor commands; base64 UTF-8 text\n");
    if(navigation) {
      int start=0,previous=-1;
      for(int code=0;code<=65536;code++) {
        char ch=(char)code;
        int bits=code==65536?-1:(Character.isJavaIdentifierPart(ch)?1:0)|(Character.isWhitespace(ch)?2:0)|((Character.isLowerCase(ch)||Character.isDigit(ch))?4:0)|(Character.isUpperCase(ch)?8:0)|(Character.isLetterOrDigit(ch)?16:0);
        if(code>0&&bits!=previous){result.append("# CHAR\t").append(start).append('\t').append(code-1).append('\t').append(previous).append('\n');start=code;}
        previous=bits;
      }
    }
    Class<?> advancedType=caretOracle?Class.forName("com.intellij.openapi.options.advanced.AdvancedSettings"):null;
    boolean transparentBefore=caretOracle&&(boolean)advancedType.getMethod("getBoolean",String.class).invoke(null,"editor.undo.transparent.caret.movement");
    if(caretOracle)result.append("# transparent_default=").append(transparentBefore).append('\n');
    for(String[] test:cases) {
      if(longOracle&&test[1].startsWith("X:"))test[1]="x".repeat(Integer.parseInt(test[1].substring(2)));
      if(caretOracle)advancedType.getMethod("setBoolean",String.class,boolean.class).invoke(null,"editor.undo.transparent.caret.movement",test[0].startsWith("transparent-"));
      Object light=Class.forName("com.intellij.testFramework.LightVirtualFile").getConstructor(String.class,CharSequence.class).newInstance(navigation&&test[0].startsWith("rust-")?"rustgit-navigation.rs":"rustgit-undo-fixture.txt",test[1]);
      Class<?> filesType=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
      Object document=filesType.getMethod("getDocument",Class.forName("com.intellij.openapi.vfs.VirtualFile")).invoke(filesType.getMethod("getInstance").invoke(null),light);
      Class<?> virtualType=Class.forName("com.intellij.openapi.vfs.VirtualFile");
      Class<?> fileManagerType=Class.forName("com.intellij.openapi.fileEditor.FileEditorManager");
      Object fileManager=focused?fileManagerType.getMethod("getInstance",projectType).invoke(null,project):null;
      Object editor;
      if(focused) {
        Class<?> descriptorType=Class.forName("com.intellij.openapi.fileEditor.OpenFileDescriptor");
        Object descriptor=descriptorType.getConstructor(projectType,virtualType).newInstance(project,light);
        editor=fileManagerType.getMethod("openTextEditor",descriptorType,boolean.class).invoke(fileManager,descriptor,true);
        if(editor==null)throw new IllegalStateException("The indentation fixture editor did not open.");
        focusFixtureEditor((Component)editorType.getMethod("getContentComponent").invoke(editor));
      } else editor=factoryType.getMethod("createEditor",docType,projectType).invoke(factory,document,project);
      StringBuilder problem=new StringBuilder();
      Timer guard=new Timer(250,event->{
        for(Window window:Window.getWindows())if(window.isShowing()&&window instanceof Dialog&&((Dialog)window).getTitle().equals("Cannot Undo")) {
          describe(window,problem);
          labels(window,problem);
          JButton close=findButton(window,"OK");if(close==null)close=findButton(window,"Close");
          if(close!=null)close.doClick();
        }
      });
      guard.start();
      try {
        Object caret=editorType.getMethod("getCaretModel").invoke(editor);
        if(navigation) {
          result.append("# HIGHLIGHTER\t").append(test[0]).append('\t').append(Class.forName("com.intellij.openapi.editor.ex.EditorEx").getMethod("getHighlighter").invoke(editor).getClass().getName()).append('\n');
          Object settings=Class.forName("com.intellij.openapi.editor.ex.EditorSettingsExternalizable").getMethod("getInstance").invoke(null);
          result.append("# OPTIONS\t").append(test[0]).append('\t').append(settings.getClass().getMethod("getCaretStopOptions").invoke(settings)).append('\n');
          if(test[0].endsWith("word-strings")||test[0].endsWith("word-braces")||test[0].endsWith("delete-empty-quote")) {
            Object highlighter=Class.forName("com.intellij.openapi.editor.ex.EditorEx").getMethod("getHighlighter").invoke(editor);
            Class<?> highlightType=Class.forName("com.intellij.openapi.editor.highlighter.EditorHighlighter"),iteratorType=Class.forName("com.intellij.openapi.editor.highlighter.HighlighterIterator");
            Object iterator=highlightType.getMethod("createIterator",int.class).invoke(highlighter,0);
            while(!(boolean)iteratorType.getMethod("atEnd").invoke(iterator)) {
              result.append("# TOKEN\t").append(test[0]);for(String property:new String[]{"getStart","getEnd","getTokenType"})result.append('\t').append(iteratorType.getMethod(property).invoke(iterator));
              if(test[0].startsWith("rust-")) {
                Object type=iteratorType.getMethod("getTokenType").invoke(iterator),scope=type.getClass().getMethod("getScope").invoke(type);
                result.append('\t').append(scope.getClass().getMethod("getLevel").invoke(scope));
                while(scope!=null){Object scopeName=scope.getClass().getMethod("getScopeName").invoke(scope);result.append('|').append(scopeName==null?"<null>":scopeName);scope=scope.getClass().getMethod("getParent").invoke(scope);}
              }
              result.append('\n');iteratorType.getMethod("advance").invoke(iterator);
            }
          }
        }
        caretType.getMethod("moveToOffset",int.class).invoke(caret,test[1].length());
        Object fileEditor=providerType.getMethod("getTextEditor",editorType).invoke(provider,editor);
        Class<?> dataType=Class.forName("com.intellij.ide.DataManager");
        Object parent=dataType.getMethod("getDataContext",Component.class).invoke(dataType.getMethod("getInstance").invoke(null),editorType.getMethod("getContentComponent").invoke(editor));
        Object context=java.lang.reflect.Proxy.newProxyInstance(contextType.getClassLoader(),new Class<?>[]{Class.forName("com.intellij.openapi.actionSystem.impl.AsyncDataContext")},(proxy,method,args)-> {
          if(method.isDefault())return java.lang.reflect.InvocationHandler.invokeDefault(proxy,method,args==null?new Object[0]:args);
          if(method.getName().equals("getData")&&args[0] instanceof String) {
            if(args[0].equals("editor")||args[0].equals("host.editor"))return editor;
            if(args[0].equals("project"))return project;
          }
          if(method.getName().equals("equals"))return proxy==args[0];
          if(method.getName().equals("hashCode"))return System.identityHashCode(proxy);
          return method.invoke(parent,args);
        });
        Object projectKey=Class.forName("com.intellij.openapi.actionSystem.CommonDataKeys").getField("PROJECT").get(null);
        if(Class.forName("com.intellij.openapi.actionSystem.DataKey").getMethod("getData",contextType).invoke(projectKey,context)!=project)throw new IllegalStateException("The undo data context lost its project.");
        for(int step=2;step<test.length;step++) {
          String command=test[step];
          if(command.startsWith("X:")) {
            for(int i=0;i<Integer.parseInt(command.substring(2));i++)typedType.getMethod("actionPerformed",editorType,char.class,contextType).invoke(typed,editor,'x',context);
          } else if(command.startsWith("N:")) {
            String[] parts=command.split(":");
            for(int i=0;i<Integer.parseInt(parts[2]);i++)for(String action:parts[1].equals("DeletePair")?new String[]{"EditorBackSpace","EditorDelete"}:new String[]{parts[1]}) {
              Object handler=managerType.getMethod("getActionHandler",String.class).invoke(manager,action);runEditorCommand(handler,editor,context);
            }
          } else if(command.equals("U")||command.equals("R")) {
            String available=command.equals("U")?"isUndoAvailable":"isRedoAvailable";
            if((boolean)undoType.getMethod(available,fileEditorType).invoke(undo,fileEditor))undoType.getMethod(command.equals("U")?"undo":"redo",fileEditorType).invoke(undo,fileEditor);
            if(problem.length()>0)throw new IllegalStateException(problem.toString());
          } else if(command.startsWith("S:")) {
            String[] offsets=command.substring(2).split(",");
            int start=offsets[0].equals("all")?((String)docType.getMethod("getText").invoke(document)).length():Integer.parseInt(offsets[0]);
            int end=offsets[1].equals("all")?((String)docType.getMethod("getText").invoke(document)).length():Integer.parseInt(offsets[1]);
            caretType.getMethod("moveToOffset",int.class).invoke(caret,end);
            Object selection=editorType.getMethod("getSelectionModel").invoke(editor);
            Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod("setSelection",int.class,int.class).invoke(selection,Math.min(start,end),Math.max(start,end));
          } else if(command.startsWith("T:")) {
            for(char character:command.substring(2).toCharArray())typedType.getMethod("actionPerformed",editorType,char.class,contextType).invoke(typed,editor,character,context);
          } else {
            String action=command.substring(2);
            if(action.equals("ShiftTab"))action="EditorUnindentSelection";
            if(action.equals("Tab")) {
              Class<?> actionManagerType=Class.forName("com.intellij.openapi.actionSystem.ActionManager");
              Object candidate=actionManagerType.getMethod("getAction",String.class).invoke(actionManagerType.getMethod("getInstance").invoke(null),"EditorIndentSelection");
              Class<?> presentationType=Class.forName("com.intellij.openapi.actionSystem.Presentation");
              Object presentation=presentationType.getConstructor().newInstance();
              Class.forName("com.intellij.openapi.editor.actionSystem.EditorAction").getMethod("updateForKeyboardAccess",editorType,presentationType,contextType).invoke(candidate,editor,presentation,context);
              action=(boolean)presentationType.getMethod("isEnabled").invoke(presentation)?"EditorIndentSelection":"EditorTab";
            }
            Object handler=managerType.getMethod("getActionHandler",String.class).invoke(manager,action);
            runEditorCommand(handler,editor,context);
          }
          if(caretOracle||navigation)appendUndoText(result,test[0],"step"+(step-1),document,editor);
        }
        if(caretOracle||navigation)continue;
        appendOracleState(result,test[0],"after",document,focused?editor:null,longOracle);
        for(int index=1;(boolean)undoType.getMethod("isUndoAvailable",fileEditorType).invoke(undo,fileEditor);index++) {
          if(index>64)throw new IllegalStateException("The undo fixture exceeded its command bound.");
          undoType.getMethod("undo",fileEditorType).invoke(undo,fileEditor);
          if(problem.length()>0)throw new IllegalStateException(problem.toString());
          appendOracleState(result,test[0],"undo"+index,document,focused?editor:null,longOracle);
        }
        for(int index=1;(boolean)undoType.getMethod("isRedoAvailable",fileEditorType).invoke(undo,fileEditor);index++) {
          if(index>64)throw new IllegalStateException("The redo fixture exceeded its command bound.");
          undoType.getMethod("redo",fileEditorType).invoke(undo,fileEditor);
          appendOracleState(result,test[0],"redo"+index,document,focused?editor:null,longOracle);
        }
      } catch(Exception error) { throw new IllegalStateException("The undo fixture failed: "+test[0],error); }
      finally {
        if(caretOracle)advancedType.getMethod("setBoolean",String.class,boolean.class).invoke(null,"editor.undo.transparent.caret.movement",transparentBefore);
        guard.stop();
        if(focused) {
          filesType.getMethod("saveDocument",docType).invoke(filesType.getMethod("getInstance").invoke(null),document);
          fileManagerType.getMethod("closeFile",virtualType).invoke(fileManager,light);
        }else factoryType.getMethod("releaseEditor",editorType).invoke(factory,editor);
      }
    }
    return result.toString();
  }

  private static void appendUndoText(StringBuilder result,String name,String phase,Object document,Object editor) throws Exception {
    String text=(String)Class.forName("com.intellij.openapi.editor.Document").getMethod("getText").invoke(document);
    result.append(name).append('\t').append(phase).append('\t').append(java.util.Base64.getEncoder().encodeToString(text.getBytes(StandardCharsets.UTF_8)));
    if(editor!=null) {
      Class<?> editorType=Class.forName("com.intellij.openapi.editor.Editor");
      Object caret=editorType.getMethod("getCaretModel").invoke(editor);
      Object selection=editorType.getMethod("getSelectionModel").invoke(editor);
      for(int offset:new int[]{(int)Class.forName("com.intellij.openapi.editor.CaretModel").getMethod("getOffset").invoke(caret),(int)Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod("getSelectionStart").invoke(selection),(int)Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod("getSelectionEnd").invoke(selection)})result.append('\t').append(text.substring(0,offset).getBytes(StandardCharsets.UTF_8).length);
    }
    result.append('\n');
  }

  private static void appendOracleState(StringBuilder result,String name,String phase,Object document,Object editor,boolean hashed) throws Exception {
    if(!hashed){appendUndoText(result,name,phase,document,editor);return;}
    StringBuilder state=new StringBuilder();appendUndoText(state,name,phase,document,editor);
    String[] parts=state.toString().stripTrailing().split("\t",-1);
    byte[] bytes=java.util.Base64.getDecoder().decode(parts[2]);
    result.append(name).append('\t').append(phase).append('\t').append(java.util.HexFormat.of().formatHex(java.security.MessageDigest.getInstance("SHA-256").digest(bytes))).append('\t').append(bytes.length);
    for(int i=3;i<parts.length;i++)result.append('\t').append(parts[i]);result.append('\n');
  }

  private static String editorMappingOracle() throws Exception {
    String[][] seeds={
      {"insert","ab","aXb","0","2","false"},
      {"space","a b","a   b","0","3","false"},
      {"tab","a\tb","a\t \tb","0","3","false"},
      {"newline","a\nb","a\n  b","0","3","false"},
      {"em-space","a\u2003b","a\u2003  b","0","3","false"},
      {"nbsp","a\u00a0b","a\u00a0  b","0","3","false"},
      {"replace","abcdef","XY","0","6","false"},
      {"unicode","αβγδε","A😀Z","0","5","false"},
      {"surrogate","a😀b","a😁b","0","4","false"},
      {"delete","abcdef","adf","0","6","false"},
      {"partial","prefix abc suffix","X","7","10","false"},
      {"whole-lines","one\nTWO\nthree","alpha\none\nTWO\nTHREE\nend","0","13","true"},
      {"whole-changed","first\nsame\nlast","FIRST\ninsert\nsame\nLAST","0","15","true"},
      {"whole-trimmed","one\nsame\nlast","one\nNEW\nlast","0","13","true"},
      {"whole-identical","one\nsame\nlast","one\nsame\nlast","0","13","true"},
      {"partial-unicode","pαβγs","A😀Z","1","4","false"},
      {"partial-newline","pabcdefs","X\nY","1","7","false"},
      {"whole-tab","a\tb\nend","X\tY\nlast","0","7","true"},
      {"whole-combining","áβx","😀γy","0","4","true"},
      {"empty","","text\nnext","0","0","true"}
    };
    java.util.ArrayList<String[]> allSeeds=new java.util.ArrayList<>(java.util.Arrays.asList(seeds));
    java.util.Random random=new java.util.Random(731);
    for(int i=0;i<24;i++) {
      StringBuilder before=new StringBuilder(),after=new StringBuilder();
      for(StringBuilder text:new StringBuilder[]{before,after}) {
        int count=2+random.nextInt(7);
        for(int row=0;row<count;row++){if(row>0)text.append('\n');text.append(new String[]{"aa","bb","cc","","dd"}[random.nextInt(5)]);}
      }
      allSeeds.add(new String[]{"line-matrix-"+i,before.toString(),after.toString(),"0",Integer.toString(before.length()),"true"});
    }
    Class<?> docType=Class.forName("com.intellij.openapi.editor.Document"),editorType=Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.EditorFactory"),caretType=Class.forName("com.intellij.openapi.editor.CaretModel"),selectionType=Class.forName("com.intellij.openapi.editor.SelectionModel");
    Object factory=factoryType.getMethod("getInstance").invoke(null);
    Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
    Class<?> appType=Class.forName("com.intellij.openapi.application.Application"),listenerType=Class.forName("com.intellij.openapi.editor.event.DocumentListener");
    StringBuilder result=new StringBuilder("# Rebased 1.1.24 native caret and selection mapping\n");
    for(String[] seed:allSeeds) {
      String initial=seed[1],value=seed[2];int start=Integer.parseInt(seed[3]),end=Integer.parseInt(seed[4]);boolean whole=Boolean.parseBoolean(seed[5]);
      Object document=factoryType.getMethod("createDocument",CharSequence.class).invoke(factory,initial);
      Object editor=factoryType.getMethod("createEditor",docType).invoke(factory,document);
      try {
        Object caret=editorType.getMethod("getCaretModel").invoke(editor),selection=editorType.getMethod("getSelectionModel").invoke(editor);
        java.util.ArrayList<Integer> boundaries=new java.util.ArrayList<>();
        for(int offset=0;offset<=initial.length();offset++)if(offset==0||offset==initial.length()||!Character.isLowSurrogate(initial.charAt(offset)))boundaries.add(offset);
        int index=0;
        for(int a:boundaries)for(int b:boundaries) {
          if(a>b)continue;
          int[] carets=a==b?new int[]{a}:new int[]{a,b};
          for(int point:carets) {
            if(initial.length()>6&&a!=b&&!(a==0&&b==initial.length()))continue;
            Runnable reset=()->{try{docType.getMethod("setText",CharSequence.class).invoke(document,initial);}catch(Exception error){throw new IllegalStateException(error);}};
            writeProbeDocument(reset);
            caretType.getMethod("moveToOffset",int.class).invoke(caret,point);
            selectionType.getMethod("setSelection",int.class,int.class).invoke(selection,a,b);
            String name=seed[0]+"-"+(index++);
            result.append("# CASE\t").append(name).append('\t').append(java.util.Base64.getEncoder().encodeToString(initial.getBytes(StandardCharsets.UTF_8))).append('\t').append(java.util.Base64.getEncoder().encodeToString(value.getBytes(StandardCharsets.UTF_8))).append('\t').append(initial.substring(0,start).getBytes(StandardCharsets.UTF_8).length).append('\t').append(initial.substring(0,end).getBytes(StandardCharsets.UTF_8).length).append('\t').append(whole).append('\n');
            appendUndoText(result,name,"before",document,editor);
            Object[] recordedEvent={null};
            Object listener=java.lang.reflect.Proxy.newProxyInstance(listenerType.getClassLoader(),new Class<?>[]{listenerType},(proxy,method,args)->{
              if(method.getName().equals("documentChanged")) {
                Object event=args[0];Class<?> eventType=Class.forName("com.intellij.openapi.editor.event.DocumentEvent");
                recordedEvent[0]=event;
                result.append("# EVENT\t").append(name);
                for(String property:new String[]{"getOffset","getOldLength","getNewLength","isWholeTextReplaced"})result.append('\t').append(eventType.getMethod(property).invoke(event));
                result.append('\n');
              }
              if(method.getName().equals("equals"))return proxy==args[0];
              if(method.getName().equals("hashCode"))return System.identityHashCode(proxy);
              if(method.isDefault())return java.lang.reflect.InvocationHandler.invokeDefault(proxy,method,args==null?new Object[0]:args);
              return null;
            });
            docType.getMethod("addDocumentListener",listenerType).invoke(document,listener);
            try {
              Runnable change=()->{try{if(whole)docType.getMethod("setText",CharSequence.class).invoke(document,value);else docType.getMethod("replaceString",int.class,int.class,CharSequence.class).invoke(document,start,end,value);}catch(Exception error){throw new IllegalStateException(error);}};
              writeProbeDocument(change);
            } finally {docType.getMethod("removeDocumentListener",listenerType).invoke(document,listener);}
            appendUndoText(result,name,"after",document,editor);
            if(recordedEvent[0]!=null) {
              Class<?> eventType=Class.forName("com.intellij.openapi.editor.event.DocumentEvent");
              int offset=(int)eventType.getMethod("getOffset").invoke(recordedEvent[0]);
              String oldText=eventType.getMethod("getOldFragment").invoke(recordedEvent[0]).toString();
              String newText=eventType.getMethod("getNewFragment").invoke(recordedEvent[0]).toString();
              for(boolean reverse:new boolean[]{true,false}) {
                String removed=reverse?newText:oldText,replacement=reverse?oldText:newText;
                Runnable change=()->{try{docType.getMethod("replaceString",int.class,int.class,CharSequence.class).invoke(document,offset,offset+removed.length(),replacement);}catch(Exception error){throw new IllegalStateException(error);}};
                writeProbeDocument(change);
                appendUndoText(result,name,reverse?"reverse":"repeat",document,editor);
              }
            }
          }
        }
      } finally {factoryType.getMethod("releaseEditor",editorType).invoke(factory,editor);}
    }
    return result.toString();
  }

  private static void writeProbeDocument(Runnable change) throws Exception {
    Class<?> appType=Class.forName("com.intellij.openapi.application.Application");
    Object app=Class.forName("com.intellij.openapi.application.ApplicationManager").getMethod("getApplication").invoke(null);
    Class<?> processorType=Class.forName("com.intellij.openapi.command.CommandProcessor");
    Object processor=processorType.getMethod("getInstance").invoke(null);
    Runnable write=()->{try{appType.getMethod("runWriteAction",Runnable.class).invoke(app,change);}catch(Exception error){throw new IllegalStateException(error);}};
    processorType.getMethod("runUndoTransparentAction",Runnable.class).invoke(processor,write);
  }

  private static String diffHistoryOracle() throws Exception {
    Class<?> editorType=Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> docType=Class.forName("com.intellij.openapi.editor.Document");
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.EditorFactory");
    Class<?> selectionType=Class.forName("com.intellij.openapi.editor.SelectionModel");
    Class<?> caretType=Class.forName("com.intellij.openapi.editor.CaretModel");
    Object editors=factoryType.getMethod("getAllEditors").invoke(factoryType.getMethod("getInstance").invoke(null));
    Object left=null,right=null;
    for(int i=0;i<java.lang.reflect.Array.getLength(editors);i++) {
      Object editor=java.lang.reflect.Array.get(editors,i);
      if(!((Component)editorType.getMethod("getContentComponent").invoke(editor)).isShowing())continue;
      Object document=editorType.getMethod("getDocument").invoke(editor);
      if(!((String)docType.getMethod("getText").invoke(document)).startsWith("Reference scroll line 001"))continue;
      if((boolean)docType.getMethod("isWritable").invoke(document))right=editor;else left=editor;
    }
    if(left==null||right==null)throw new IllegalStateException("The mapped diff editors are unavailable.");
    Object document=editorType.getMethod("getDocument").invoke(right);
    Object project=editorType.getMethod("getProject").invoke(right);
    Class<?> providerType=Class.forName("com.intellij.openapi.fileEditor.impl.text.TextEditorProvider");
    Class<?> fileEditorType=Class.forName("com.intellij.openapi.fileEditor.FileEditor");
    Object provider=providerType.getMethod("getInstance").invoke(null);
    Object fileEditor=providerType.getMethod("getTextEditor",editorType).invoke(provider,right);
    Object leftFileEditor=providerType.getMethod("getTextEditor",editorType).invoke(provider,left);
    StringBuilder result=new StringBuilder("# Rebased mapped File Cache Conflict history\n");
    result.append("# left_file=").append(fileEditorType.getMethod("getFile").invoke(leftFileEditor)).append(" right_file=").append(fileEditorType.getMethod("getFile").invoke(fileEditor)).append('\n');
    for(Object editor:new Object[]{left,right}) {
      Object doc=editorType.getMethod("getDocument").invoke(editor);int length=(int)docType.getMethod("getTextLength").invoke(doc);
      caretType.getMethod("moveToOffset",int.class).invoke(editorType.getMethod("getCaretModel").invoke(editor),length);
      selectionType.getMethod("setSelection",int.class,int.class).invoke(editorType.getMethod("getSelectionModel").invoke(editor),0,length);
    }
    appendUndoText(result,"left-apply-right-undo","before",document,right);
    focusFixtureEditor((Component)editorType.getMethod("getContentComponent").invoke(left));
    applyConflict(false);
    appendUndoText(result,"left-apply-right-undo","after",document,right);
    focusFixtureEditor((Component)editorType.getMethod("getContentComponent").invoke(right));
    Object caret=editorType.getMethod("getCaretModel").invoke(right),selection=editorType.getMethod("getSelectionModel").invoke(right);
    caretType.getMethod("moveToOffset",int.class).invoke(caret,2);selectionType.getMethod("removeSelection").invoke(selection);
    appendUndoText(result,"left-apply-right-undo","moved",document,right);
    Class<?> undoType=Class.forName("com.intellij.openapi.command.undo.UndoManager");
    Object undo=undoType.getMethod("getInstance",Class.forName("com.intellij.openapi.project.Project")).invoke(null,project);
    undoType.getMethod("undo",fileEditorType).invoke(undo,fileEditor);
    appendUndoText(result,"left-apply-right-undo","undo1",document,right);
    if(!((String)docType.getMethod("getText").invoke(document)).contains("memory")) {
      undoType.getMethod("undo",fileEditorType).invoke(undo,fileEditor);appendUndoText(result,"left-apply-right-undo","undo2",document,right);
    }
    caretType.getMethod("moveToOffset",int.class).invoke(caret,2);selectionType.getMethod("removeSelection").invoke(selection);
    appendUndoText(result,"left-apply-right-undo","redo-moved",document,right);
    undoType.getMethod("redo",fileEditorType).invoke(undo,fileEditor);
    appendUndoText(result,"left-apply-right-undo","redo1",document,right);
    if(((String)docType.getMethod("getText").invoke(document)).contains("memory")) {
      undoType.getMethod("redo",fileEditorType).invoke(undo,fileEditor);appendUndoText(result,"left-apply-right-undo","redo2",document,right);
    }
    String disk=(String)docType.getMethod("getText").invoke(document);int start=disk.indexOf("disk");
    int[][] ranges={{start,start},{start+2,start+2},{start+4,start+4},{start+6,start+6},{disk.length(),disk.length()},{0,disk.length()},{start+1,start+3}};
    for(int i=0;i<ranges.length;i++) {
      String name="mapped-position-"+i;
      caretType.getMethod("moveToOffset",int.class).invoke(caret,ranges[i][1]);
      selectionType.getMethod("setSelection",int.class,int.class).invoke(selection,ranges[i][0],ranges[i][1]);
      appendUndoText(result,name,"moved",document,right);
      undoType.getMethod("undo",fileEditorType).invoke(undo,fileEditor);
      appendUndoText(result,name,"undo",document,right);
      if(!((String)docType.getMethod("getText").invoke(document)).contains("memory"))throw new IllegalStateException("A foreign diff editor restored state before undo.");
      undoType.getMethod("redo",fileEditorType).invoke(undo,fileEditor);
      appendUndoText(result,name,"redo",document,right);
    }
    Class<?> filesType=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
    filesType.getMethod("saveDocument",docType).invoke(filesType.getMethod("getInstance").invoke(null),document);
    return result.toString();
  }

  private static void runEditorCommand(Object handler,Object editor,Object context) throws Exception {
    Class<?> handlerType=Class.forName("com.intellij.openapi.editor.actionSystem.EditorActionHandler");
    Class<?> editorType=Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> contextType=Class.forName("com.intellij.openapi.actionSystem.DataContext");
    Class<?> processorType=Class.forName("com.intellij.openapi.command.CommandProcessor");
    Object processor=processorType.getMethod("getInstance").invoke(null);
    Object group=handlerType.getMethod("getCommandGroupId",editorType).invoke(handler,editor);
    Runnable runnable=()->{try { handlerType.getMethod("execute",editorType,Class.forName("com.intellij.openapi.editor.Caret"),contextType).invoke(handler,editor,null,context); }catch(Exception error){throw new IllegalStateException(error);}};
    Class<?> policyType=Class.forName("com.intellij.openapi.command.UndoConfirmationPolicy");
    processorType.getMethod("executeCommand",Class.forName("com.intellij.openapi.project.Project"),Runnable.class,String.class,Object.class,policyType,Class.forName("com.intellij.openapi.editor.Document")).invoke(processor,editorType.getMethod("getProject").invoke(editor),runnable,"RustGit undo fixture",group,policyType.getField("DEFAULT").get(null),editorType.getMethod("getDocument").invoke(editor));
  }

  private static void focusFixtureEditor(Component content) throws Exception {
    // Let the real focus provider capture this FileEditor for command history.
    Window window=SwingUtilities.getWindowAncestor(content);
    if(window==null)throw new IllegalStateException("The fixture editor has no window.");
    window.toFront();
    content.requestFocusInWindow();
    Class<?> focusType=Class.forName("com.intellij.openapi.wm.IdeFocusManager");
    focusType.getMethod("requestFocus",Component.class,boolean.class).invoke(focusType.getMethod("getGlobalInstance").invoke(null),content,true);
    SecondaryLoop loop=Toolkit.getDefaultToolkit().getSystemEventQueue().createSecondaryLoop();
    long deadline=System.nanoTime()+5_000_000_000L;
    Timer timer=new Timer(25,event->{
      Component owner=KeyboardFocusManager.getCurrentKeyboardFocusManager().getFocusOwner();
      if(owner==content || (owner!=null&&SwingUtilities.isDescendingFrom(owner,content)) || System.nanoTime()>deadline)loop.exit();
    });
    timer.start();
    try{loop.enter();}finally{timer.stop();}
    Component owner=KeyboardFocusManager.getCurrentKeyboardFocusManager().getFocusOwner();
    if(owner!=content && (owner==null||!SwingUtilities.isDescendingFrom(owner,content)))throw new IllegalStateException("The reference fixture editor did not receive focus.");
  }

  private static String syntaxRustOracle(String corpus) throws Exception {
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.highlighter.EditorHighlighterFactory");
    Class<?> highlighterType=Class.forName("com.intellij.openapi.editor.highlighter.EditorHighlighter");
    Class<?> iteratorType=Class.forName("com.intellij.openapi.editor.highlighter.HighlighterIterator");
    Class<?> attributesType=Class.forName("com.intellij.openapi.editor.markup.TextAttributes");
    Class<?> schemeType=Class.forName("com.intellij.openapi.editor.colors.EditorColorsScheme");
    Class<?> colorsType=Class.forName("com.intellij.openapi.editor.colors.EditorColorsManager");
    Object scheme=colorsType.getMethod("getGlobalScheme").invoke(colorsType.getMethod("getInstance").invoke(null));
    Object factory=factoryType.getMethod("getInstance").invoke(null);
    Color foreground=(Color)schemeType.getMethod("getDefaultForeground").invoke(scheme);
    Color background=(Color)schemeType.getMethod("getDefaultBackground").invoke(scheme);
    StringBuilder result=new StringBuilder("# Rebased 1.1.24 TextMate Rust, UTF-8 byte offsets\n");
    result.append("# scheme=").append(schemeType.getMethod("getName").invoke(scheme)).append(" foreground=").append(color(foreground)).append(" background=").append(color(background)).append('\n');
    Object sample=factoryType.getMethod("createEditorHighlighter",Class.forName("com.intellij.openapi.project.Project"),String.class).invoke(factory,null,"syntax.rs");
    Class<?> themeType=Class.forName("org.jetbrains.plugins.textmate.language.syntax.highlighting.TextMateTheme",true,sample.getClass().getClassLoader());
    Object theme=themeType.getField("INSTANCE").get(null);
    java.util.List<String> rules=new java.util.ArrayList<>();
    for(Object rule:(java.util.Set<?>)themeType.getMethod("getRules").invoke(theme))rules.add(rule.toString());
    java.util.Collections.sort(rules);
    for(String rule:rules) {
      Object key=themeType.getMethod("getTextAttributesKey",CharSequence.class).invoke(theme,rule);
      Object attributes=schemeType.getMethod("getAttributes",Class.forName("com.intellij.openapi.editor.colors.TextAttributesKey")).invoke(scheme,key);
      if(attributes==null)continue;
      result.append("# rule\t").append(rule).append('\t').append(color((Color)attributesType.getMethod("getForegroundColor").invoke(attributes)))
        .append('\t').append(color((Color)attributesType.getMethod("getBackgroundColor").invoke(attributes))).append('\t').append(attributesType.getMethod("getFontType").invoke(attributes))
        .append('\t').append(attributesType.getMethod("getEffectType").invoke(attributes)).append('\t').append(color((Color)attributesType.getMethod("getEffectColor").invoke(attributes))).append('\n');
    }
    for(String entry:Files.readAllLines(Paths.get(corpus),StandardCharsets.UTF_8)) {
      if(entry.isEmpty()||entry.startsWith("#"))continue;
      String[] fields=entry.split("\t",2);
      String text=new String(java.util.Base64.getDecoder().decode(fields[1]),StandardCharsets.UTF_8);
      Object highlighter=factoryType.getMethod("createEditorHighlighter",Class.forName("com.intellij.openapi.project.Project"),String.class).invoke(factory,null,"syntax.rs");
      highlighterType.getMethod("setText",CharSequence.class).invoke(highlighter,text);
      Object iterator=highlighterType.getMethod("createIterator",int.class).invoke(highlighter,0);
      boolean hasRust=false;
      while(!(boolean)iteratorType.getMethod("atEnd").invoke(iterator)) {
        int start=(int)iteratorType.getMethod("getStart").invoke(iterator),end=(int)iteratorType.getMethod("getEnd").invoke(iterator);
        String scope=iteratorType.getMethod("getTokenType").invoke(iterator).toString();
        hasRust|=scope.contains("source.rust");
        Object attributes=iteratorType.getMethod("getTextAttributes").invoke(iterator);
        Color fg=(Color)attributesType.getMethod("getForegroundColor").invoke(attributes);
        Color bg=(Color)attributesType.getMethod("getBackgroundColor").invoke(attributes);
        Color effect=(Color)attributesType.getMethod("getEffectColor").invoke(attributes);
        result.append(fields[0]).append('\t').append(text.substring(0,start).getBytes(StandardCharsets.UTF_8).length).append('\t').append(text.substring(0,end).getBytes(StandardCharsets.UTF_8).length)
          .append('\t').append(color(fg==null?foreground:fg)).append('\t').append(color(bg)).append('\t').append(attributesType.getMethod("getFontType").invoke(attributes))
          .append('\t').append(attributesType.getMethod("getEffectType").invoke(attributes)).append('\t').append(color(effect)).append('\t')
          .append(java.util.Base64.getEncoder().encodeToString(scope.getBytes(StandardCharsets.UTF_8))).append('\n');
        iteratorType.getMethod("advance").invoke(iterator);
      }
      if(!hasRust)throw new IllegalStateException("The Rust TextMate grammar is unavailable: "+fields[0]);
    }
    return result.toString();
  }

  private static String color(Color value) {
    return value==null?"-":String.format("%08x",value.getRGB());
  }

  private static void scrollConflict(boolean right, int row) throws ReflectiveOperationException {
    Class<?> factoryType = Class.forName("com.intellij.openapi.editor.EditorFactory");
    Class<?> editorType = Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> documentType = Class.forName("com.intellij.openapi.editor.Document");
    Class<?> scrollingType = Class.forName("com.intellij.openapi.editor.ScrollingModel");
    Object factory = factoryType.getMethod("getInstance").invoke(null);
    Object editors = factoryType.getMethod("getAllEditors").invoke(factory);
    for (int index = 0; index < java.lang.reflect.Array.getLength(editors); index++) {
      Object editor = java.lang.reflect.Array.get(editors, index);
      if (!((Component)editorType.getMethod("getContentComponent").invoke(editor)).isShowing()) continue;
      Object document = editorType.getMethod("getDocument").invoke(editor);
      String text = (String)documentType.getMethod("getText").invoke(document);
      if (!text.startsWith("Reference scroll line 001\n") || (boolean)documentType.getMethod("isWritable").invoke(document) != right) continue;
      Object scrolling = editorType.getMethod("getScrollingModel").invoke(editor);
      int lineHeight = (int)editorType.getMethod("getLineHeight").invoke(editor);
      scrollingType.getMethod("disableAnimation").invoke(scrolling);
      scrollingType.getMethod("scrollVertically", int.class).invoke(scrolling, row * lineHeight);
      scrollingType.getMethod("enableAnimation").invoke(scrolling);
      return;
    }
    throw new IllegalStateException("The scroll fixture editor is not visible.");
  }

  private static String rangeMarkerOracle() throws ReflectiveOperationException {
    Class<?> documentType=Class.forName("com.intellij.openapi.editor.Document");
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.EditorFactory");
    Object document=factoryType.getMethod("createDocument",CharSequence.class).invoke(factoryType.getMethod("getInstance").invoke(null),"abcdef");
    Class<?> eventType=Class.forName("com.intellij.openapi.editor.impl.event.DocumentEventImpl");
    java.lang.reflect.Constructor<?> constructor=eventType.getConstructor(documentType,int.class,CharSequence.class,CharSequence.class,long.class,boolean.class,int.class,int.class,int.class,int.class);
    Class<?> scalarType=Class.forName("com.intellij.openapi.util.TextRangeScalarUtil");
    java.lang.reflect.Method pack=scalarType.getMethod("toScalarRange",int.class,int.class);
    java.lang.reflect.Method startOffset=scalarType.getMethod("startOffset",long.class);
    java.lang.reflect.Method endOffset=scalarType.getMethod("endOffset",long.class);
    java.lang.reflect.Method apply=Class.forName("com.intellij.openapi.editor.impl.RangeMarkerImpl").getMethod("applyChange",Class.forName("com.intellij.openapi.editor.event.DocumentEvent"),long.class,boolean.class,boolean.class,boolean.class);
    StringBuilder result=new StringBuilder("# Rebased 1.1.24 RangeMarkerImpl.applyChange; greedy left/right; ASCII abcdef\n");
    for(int start=0;start<=6;start++)for(int end=start;end<=6;end++) {
      long marker=(long)pack.invoke(null,start,end);
      for(int from=0;from<=6;from++)for(int to=from;to<=6;to++)for(String replacement:new String[]{"","X","QQ"}) {
        Object event=constructor.newInstance(document,from,"abcdef".substring(from,to),replacement,0L,false,from,to-from,from,6);
        long updated=(long)apply.invoke(null,event,marker,true,true,false);
        int nextStart=updated==-1?-1:(int)startOffset.invoke(null,updated);
        int nextEnd=updated==-1?-1:(int)endOffset.invoke(null,updated);
        result.append(start).append('\t').append(end).append('\t').append(from).append('\t').append(to).append('\t').append(replacement.length()).append('\t').append(nextStart).append('\t').append(nextEnd).append('\n');
      }
    }
    return result.toString();
  }

  private static String describeError(Throwable error) {
    StringBuilder result=new StringBuilder("ERROR ");
    for(int depth=0;error!=null && depth<10;depth++,error=error.getCause()) {
      if(depth>0)result.append("; caused by ");
      result.append(error);
    }
    return result.toString();
  }

  private static void expandConflictFold() throws ReflectiveOperationException {
    Class<?> factoryType=Class.forName("com.intellij.openapi.editor.EditorFactory");
    Class<?> editorType=Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> documentType=Class.forName("com.intellij.openapi.editor.Document");
    Object editors=factoryType.getMethod("getAllEditors").invoke(factoryType.getMethod("getInstance").invoke(null));
    for(int index=0;index<java.lang.reflect.Array.getLength(editors);index++) {
      Object editor=java.lang.reflect.Array.get(editors,index);
      Component content=(Component)editorType.getMethod("getContentComponent").invoke(editor);
      if(!content.isShowing())continue;
      Object document=editorType.getMethod("getDocument").invoke(editor);
      String text=(String)documentType.getMethod("getText").invoke(document);
      if(!text.startsWith("Reference scroll line 001\n") || (boolean)documentType.getMethod("isWritable").invoke(document))continue;
      Class<?> foldingType=Class.forName("com.intellij.openapi.editor.FoldingModel");
      Class<?> regionType=Class.forName("com.intellij.openapi.editor.FoldRegion");
      Object folding=editorType.getMethod("getFoldingModel").invoke(editor);
      Object regions=foldingType.getMethod("getAllFoldRegions").invoke(folding);
      Object target=null;int longest=0;
      for(int region=0;region<java.lang.reflect.Array.getLength(regions);region++) {
        Object candidate=java.lang.reflect.Array.get(regions,region);
        int start=(int)regionType.getMethod("getStartOffset").invoke(candidate);
        int end=(int)regionType.getMethod("getEndOffset").invoke(candidate);
        if(start==0 && end>longest && !(boolean)regionType.getMethod("isExpanded").invoke(candidate)){target=candidate;longest=end;}
      }
      if(target==null)throw new IllegalStateException("The first collapsed region is unavailable.");
      Object selected=target;
      Runnable expand=()->{try{regionType.getMethod("setExpanded",boolean.class).invoke(selected,true);}catch(ReflectiveOperationException error){throw new RuntimeException(error);}};
      foldingType.getMethod("runBatchFoldingOperation",Runnable.class).invoke(folding,expand);
      return;
    }
    throw new IllegalStateException("The isolated folded editor is unavailable.");
  }

  private static void applyConflict(boolean append) throws ReflectiveOperationException {
    Class<?> editorType = Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> documentType = Class.forName("com.intellij.openapi.editor.Document");
    Class<?> factoryType = Class.forName("com.intellij.openapi.editor.EditorFactory");
    Object editors = factoryType.getMethod("getAllEditors").invoke(factoryType.getMethod("getInstance").invoke(null));
    for (int index = 0; index < java.lang.reflect.Array.getLength(editors); index++) {
      Object editor = java.lang.reflect.Array.get(editors, index);
      Component content = (Component)editorType.getMethod("getContentComponent").invoke(editor);
      if (!content.isShowing()) continue;
      Object document = editorType.getMethod("getDocument").invoke(editor);
      String text = (String)documentType.getMethod("getText").invoke(document);
      if (!text.startsWith("Reference scroll line 001") || (boolean)documentType.getMethod("isWritable").invoke(document)) continue;
      Class<?> managerType = Class.forName("com.intellij.ide.DataManager");
      Object manager = managerType.getMethod("getInstance").invoke(null);
      Object context = managerType.getMethod("getDataContext", Component.class).invoke(manager, content);
      Object key = Class.forName("com.intellij.diff.tools.util.DiffDataKeys").getField("DIFF_VIEWER").get(null);
      Object viewer = Class.forName("com.intellij.openapi.actionSystem.DataKey").getMethod("getData", Class.forName("com.intellij.openapi.actionSystem.DataContext")).invoke(key, context);
      java.util.List<?> changes = (java.util.List<?>)viewer.getClass().getMethod("getDiffChanges").invoke(viewer);
      Object change = changes.get(0);
      Class<?> sideType = Class.forName("com.intellij.diff.util.Side");
      Object left = sideType.getField("LEFT").get(null);
      java.lang.reflect.Method apply = viewer.getClass().getMethod(append ? "appendChange" : "replaceChange", Class.forName("com.intellij.diff.tools.simple.SimpleDiffChange"), sideType);
      Runnable action = () -> { try { apply.invoke(viewer, change, left); } catch (ReflectiveOperationException error) { throw new RuntimeException(error); } };
      Object project = editorType.getMethod("getProject").invoke(editor);
      Class.forName("com.intellij.openapi.command.WriteCommandAction").getMethod("runWriteCommandAction", Class.forName("com.intellij.openapi.project.Project"), Runnable.class).invoke(null, project, action);
      return;
    }
    throw new IllegalStateException("The isolated scroll fixture is not visible.");
  }

  private static void popupConflict(boolean right, boolean all) throws ReflectiveOperationException {
    Class<?> factoryType = Class.forName("com.intellij.openapi.editor.EditorFactory");
    Class<?> editorType = Class.forName("com.intellij.openapi.editor.Editor");
    Class<?> documentType = Class.forName("com.intellij.openapi.editor.Document");
    Object editors = factoryType.getMethod("getAllEditors").invoke(factoryType.getMethod("getInstance").invoke(null));
    for (int index = 0; index < java.lang.reflect.Array.getLength(editors); index++) {
      Object editor = java.lang.reflect.Array.get(editors, index);
      Component content = (Component)editorType.getMethod("getContentComponent").invoke(editor);
      Object document = editorType.getMethod("getDocument").invoke(editor);
      String text = (String)documentType.getMethod("getText").invoke(document);
      if (!content.isShowing() || !text.startsWith("Reference scroll line 001") || (boolean)documentType.getMethod("isWritable").invoke(document) != right) continue;
      content.requestFocusInWindow();
      if(all) {
        Object selection=editorType.getMethod("getSelectionModel").invoke(editor);
        Class.forName("com.intellij.openapi.editor.SelectionModel").getMethod("setSelection",int.class,int.class).invoke(selection,0,text.length());
      }
      Object scrolling=editorType.getMethod("getScrollingModel").invoke(editor);
      Rectangle visible=(Rectangle)Class.forName("com.intellij.openapi.editor.ScrollingModel").getMethod("getVisibleArea").invoke(scrolling);
      int x=40,y=visible.y+33;
      content.dispatchEvent(new MouseEvent(content, MouseEvent.MOUSE_PRESSED, System.currentTimeMillis(), InputEvent.BUTTON3_DOWN_MASK, x,y,1,false,MouseEvent.BUTTON3));
      content.dispatchEvent(new MouseEvent(content, MouseEvent.MOUSE_RELEASED, System.currentTimeMillis(), 0,x,y,1,true,MouseEvent.BUTTON3));
      return;
    }
    throw new IllegalStateException("The conflict fixture editor is unavailable.");
  }

  private static void showFileConflict(String mode) throws ReflectiveOperationException {
    Class<?> projects = Class.forName("com.intellij.openapi.project.ProjectManager");
    Object manager = projects.getMethod("getInstance").invoke(null);
    Object project = java.lang.reflect.Array.get(projects.getMethod("getOpenProjects").invoke(manager), 0);
    Class<?> projectType = Class.forName("com.intellij.openapi.project.Project");
    String base = (String)projectType.getMethod("getBasePath").invoke(project);
    Class<?> localFiles = Class.forName("com.intellij.openapi.vfs.LocalFileSystem");
    Object files = localFiles.getMethod("getInstance").invoke(null);
    Object file = localFiles.getMethod("findFileByPath", String.class).invoke(files, base + "/src/main.rs");
    if (file == null) throw new IllegalStateException("The isolated reference file is unavailable.");
    Class<?> factoryType = Class.forName("com.intellij.openapi.editor.EditorFactory");
    Object factory = factoryType.getMethod("getInstance").invoke(null);
    Object document = factoryType.getMethod("createDocument", CharSequence.class).invoke(factory, "// Memory changes\nfn main() {\n    println!(\"memory\");\n}\n");
    if (mode.equals("file-conflict-scroll")) {
      StringBuilder disk = new StringBuilder(), memory = new StringBuilder();
      for (int line = 1; line <= 200; line++) {
        String text = String.format("Reference scroll line %03d\n", line);
        disk.append(text);
        if (line < 121 || line > 140) memory.append(text);
        if (line == 40) for (int added = 1; added <= 60; added++) memory.append(String.format("Inserted scroll line %03d\n", added));
      }
      file = Class.forName("com.intellij.testFramework.LightVirtualFile").getConstructor(String.class, CharSequence.class).newInstance("scroll-reference.txt", disk);
      document = factoryType.getMethod("createDocument", CharSequence.class).invoke(factory, memory);
    } else if (mode.equals("file-conflict-transfer") || mode.equals("file-conflict-eof") || mode.equals("file-conflict-history")) {
      String disk = mode.equals("file-conflict-eof") ? "Reference scroll line 001" : "Reference scroll line 001\ndisk α\ncommon tail\n";
      String memory = mode.equals("file-conflict-eof") ? disk + "\n" : "Reference scroll line 001\nmemory β\ncommon tail\n";
      file = Class.forName("com.intellij.testFramework.LightVirtualFile").getConstructor(String.class, CharSequence.class).newInstance("transfer-reference.txt", disk);
      document = factoryType.getMethod("createDocument", CharSequence.class).invoke(factory, memory);
    }
    if(mode.equals("file-conflict-history")) {
      Class<?> filesType=Class.forName("com.intellij.openapi.fileEditor.FileDocumentManager");
      document=filesType.getMethod("getDocument",Class.forName("com.intellij.openapi.vfs.VirtualFile")).invoke(filesType.getMethod("getInstance").invoke(null),file);
      Object memoryDocument=document;
      Runnable change=()->{try {Class.forName("com.intellij.openapi.editor.Document").getMethod("setText",CharSequence.class).invoke(memoryDocument,"Reference scroll line 001\nmemory β\ncommon tail\n");}catch(Exception error){throw new IllegalStateException(error);}};
      Class.forName("com.intellij.openapi.command.WriteCommandAction").getMethod("runWriteCommandAction",projectType,Runnable.class).invoke(null,project,change);
    }
    Class<?> dialogType = Class.forName("com.intellij.openapi.fileEditor.impl.ConflictResolverDialog");
    java.lang.reflect.Constructor<?> constructor = dialogType.getDeclaredConstructor(projectType);
    constructor.setAccessible(true);
    Object dialog = constructor.newInstance(project);
    java.lang.reflect.Method show = dialogType.getDeclaredMethod("askReloadFromDisk", Class.forName("com.intellij.openapi.vfs.VirtualFile"), Class.forName("com.intellij.openapi.editor.Document"));
    show.setAccessible(true);
    show.invoke(dialog, file, document);
  }

  private static Iterable<?> shownPopups() throws ReflectiveOperationException {
    Class<?> type = Class.forName("com.intellij.ui.popup.AbstractPopup");
    java.lang.reflect.Field field = type.getDeclaredField("all");
    field.setAccessible(true);
    Object list = field.get(null);
    return (Iterable<?>)list.getClass().getMethod("toStrongList").invoke(list);
  }

  private static JTree findChangesTree() {
    for (Window window : Window.getWindows()) {
      if (!window.isShowing()) continue;
      JTree tree = findTree(window);
      if (tree != null) return tree;
    }
    return null;
  }

  private static JTree findTree(Component component) {
    if (!component.isShowing()) return null;
    if (component instanceof JTree && component.getClass().getName().contains("Changes")) return (JTree)component;
    if (component instanceof Container) for (Component child : ((Container)component).getComponents()) {
      JTree found = findTree(child);
      if (found != null) return found;
    }
    return null;
  }

  private static JMenuItem findItem(String prefix) {
    for (Window window : Window.getWindows()) {
      JMenuItem found = findItemIn(window, prefix);
      if (found != null) return found;
    }
    return null;
  }

  private static Dialog editCommitMessageDialog() {
    for (Window window : Window.getWindows()) {
      if (window.isShowing() && window instanceof Dialog dialog
          && dialog.getTitle().equals("Edit Commit Message")) return dialog;
    }
    return null;
  }

  private static void openHeadCommitMessage() throws Exception {
    Class<?> projectType = runtimeClass("com.intellij.openapi.project.Project");
    Class<?> manager = runtimeClass("com.intellij.openapi.project.ProjectManager");
    Object managerInstance = manager.getMethod("getInstance").invoke(null);
    Object[] projects = (Object[])manager.getMethod("getOpenProjects").invoke(managerInstance);
    if (projects.length != 1) throw new IllegalStateException("Expected one fixture project.");
    Object project = projects[0];
    Class<?> actions = runtimeClass("com.intellij.openapi.actionSystem.ActionManager");
    Object actionManager = actions.getMethod("getInstance").invoke(null);
    Object editAction = actions.getMethod("getAction", String.class).invoke(actionManager, "Git.Reword.Commit");
    if (editAction == null) throw new IllegalStateException("Git.Reword.Commit is unavailable.");
    ClassLoader gitLoader = editAction.getClass().getClassLoader();
    Class<?> repositoryManager = Class.forName("git4idea.repo.GitRepositoryManager", true, gitLoader);
    Object repositories = repositoryManager.getMethod("getInstance", projectType).invoke(null, project);
    java.util.List<?> roots = (java.util.List<?>)repositoryManager.getMethod("getRepositories").invoke(repositories);
    if (roots.size() != 1) throw new IllegalStateException("Expected one fixture Git root.");
    Class<?> reword = Class.forName("git4idea.rebase.GitRewordService", true, gitLoader);
    Object service = projectType.getMethod("getService", Class.class).invoke(project, reword);
    java.lang.reflect.Method launch = java.util.Arrays.stream(reword.getMethods())
      .filter(method -> method.getName().startsWith("launchRewordForHeads"))
      .findFirst().orElseThrow();
    launch.invoke(service, roots);
  }

  private static JMenuItem findItemIn(Component component, String prefix) {
    if (!component.isShowing()) return null;
    if (component instanceof JMenuItem && ((JMenuItem)component).getText().startsWith(prefix)) return (JMenuItem)component;
    if (component instanceof Container) for (Component child : ((Container)component).getComponents()) {
      JMenuItem found = findItemIn(child, prefix);
      if (found != null) return found;
    }
    return null;
  }

  private static JButton findButton(Component component, String text) {
    if (component instanceof JButton && ((JButton)component).getText().replace("&", "").equals(text)) return (JButton)component;
    if (component instanceof Container) for (Component child : ((Container)component).getComponents()) {
      JButton found = findButton(child, text);
      if (found != null) return found;
    }
    return null;
  }

  private static boolean disableDefenderOption(Component component) {
    if(component instanceof AbstractButton) {
      AbstractButton button=(AbstractButton)component;
      if(button.getText()!=null&&button.getText().contains("Microsoft Defender exclusions")) {
        if(button.isSelected())button.doClick();
        if(button.isSelected())throw new IllegalStateException("The Defender option remains selected.");
        return true;
      }
    }
    if(component instanceof Container)for(Component child:((Container)component).getComponents())if(disableDefenderOption(child))return true;
    return false;
  }

  private static void openCommitPopup(javax.swing.JTable table,String output) {
    int row=Math.min(1,table.getRowCount()-1);table.setRowSelectionInterval(row,row);table.requestFocusInWindow();
    Timer delay=new Timer(1500,event->{try {
      Rectangle b=table.getCellRect(row,0,true);int x=80,y=b.y+b.height/2;
      table.dispatchEvent(new MouseEvent(table,MouseEvent.MOUSE_PRESSED,System.currentTimeMillis(),InputEvent.BUTTON3_DOWN_MASK,x,y,1,false,MouseEvent.BUTTON3));
      table.dispatchEvent(new MouseEvent(table,MouseEvent.MOUSE_RELEASED,System.currentTimeMillis(),0,x,y,1,true,MouseEvent.BUTTON3));
      Timer snap=new Timer(2000,e->{try{write(output,snapshot());}catch(Throwable error){write(output,describeError(error));}});snap.setRepeats(false);snap.start();
    }catch(Throwable error){write(output,describeError(error));}});delay.setRepeats(false);delay.start();
  }

  private static Class<?> runtimeClass(String name) throws Exception {
    try{return Class.forName(name);}catch(ClassNotFoundException ignored){}
    Object plugins=Class.forName("com.intellij.ide.plugins.PluginManagerCore").getMethod("getPlugins").invoke(null);
    for(int i=0;i<java.lang.reflect.Array.getLength(plugins);i++) {
      Object plugin=java.lang.reflect.Array.get(plugins,i);
      ClassLoader loader=(ClassLoader)Class.forName("com.intellij.ide.plugins.IdeaPluginDescriptor").getMethod("getPluginClassLoader").invoke(plugin);
      if(loader!=null)try{return loader.loadClass(name);}catch(ClassNotFoundException ignored){}
    }
    throw new ClassNotFoundException(name);
  }

  private static javax.swing.JTable findLogTable(Component c) {
    if(c.isShowing()&&c instanceof javax.swing.JTable&&c.getClass().getName().contains("Log")&&c.getClass().getName().contains("GraphTable"))return (javax.swing.JTable)c;
    if(c instanceof Container)for(Component child:((Container)c).getComponents()){javax.swing.JTable table=findLogTable(child);if(table!=null)return table;}
    return null;
  }

  private static String snapshot() {
    StringBuilder result = new StringBuilder();
    for (Window window : Window.getWindows()) {
      if (!window.isShowing()) continue;
      result.append("WINDOW ").append(window.getClass().getName()).append(" ");
      if (window instanceof Frame) result.append(((Frame)window).getTitle());
      if (window instanceof Dialog) result.append(((Dialog)window).getTitle());
      result.append(" bounds=").append(window.getBounds());
      result.append("\n");
      describe(window, result);
    }
    try {
      Class<?> factoryType = Class.forName("com.intellij.openapi.editor.EditorFactory");
      Class<?> editorType = Class.forName("com.intellij.openapi.editor.Editor");
      Class<?> documentType = Class.forName("com.intellij.openapi.editor.Document");
      Object factory = factoryType.getMethod("getInstance").invoke(null);
      Object editors = factoryType.getMethod("getAllEditors").invoke(factory);
      for (int index = 0; index < java.lang.reflect.Array.getLength(editors); index++) {
        Object editor = java.lang.reflect.Array.get(editors, index);
        Component content = (Component)editorType.getMethod("getContentComponent").invoke(editor);
        if (!content.isShowing()) continue;
        Object document = editorType.getMethod("getDocument").invoke(editor);
        String text = (String)documentType.getMethod("getText").invoke(document);
        result.append("EDITOR viewer=").append(editorType.getMethod("isViewer").invoke(editor))
          .append(" writable=").append(documentType.getMethod("isWritable").invoke(document))
          .append(" line_height=").append(editorType.getMethod("getLineHeight").invoke(editor))
          .append(" gutter=").append(((Component)editorType.getMethod("getGutter").invoke(editor)).getWidth())
          .append(" content=").append(content.getLocationOnScreen()).append("/").append(content.getSize())
          .append(" gutter_at=").append(((Component)editorType.getMethod("getGutter").invoke(editor)).getLocationOnScreen())
          .append(" visible=").append(Class.forName("com.intellij.openapi.editor.ScrollingModel").getMethod("getVisibleArea").invoke(editorType.getMethod("getScrollingModel").invoke(editor)))
          .append(" prefix=").append(text.substring(0, Math.min(72, text.length())).replace("\n", "\\n")).append("\n");
        if (text.startsWith("Reference scroll line 001") && text.length() < 180) result.append("FIXTURE_TEXT writable=").append(documentType.getMethod("isWritable").invoke(document)).append(" text=").append(text.replace("\n", "\\n")).append("\n");
        if(text.startsWith("Reference scroll line 001")) {
          java.util.zip.CRC32 crc=new java.util.zip.CRC32();crc.update(text.getBytes(StandardCharsets.UTF_8));
          result.append("FIXTURE_STATE writable=").append(documentType.getMethod("isWritable").invoke(document)).append(" lines=").append(documentType.getMethod("getLineCount").invoke(document)).append(" crc=").append(Long.toHexString(crc.getValue())).append("\n");
          Class<?> logicalType=Class.forName("com.intellij.openapi.editor.LogicalPosition");
          int lineCount=(int)documentType.getMethod("getLineCount").invoke(document);
          for(int row:new int[]{0,40,100,120,140,180,200,lineCount-1}) {
            if(row>=lineCount)continue;
            Object position=logicalType.getConstructor(int.class,int.class).newInstance(row,0);
            Point point=(Point)editorType.getMethod("logicalPositionToXY",logicalType).invoke(editor,position);
            result.append("REF_ROW writable=").append(documentType.getMethod("isWritable").invoke(document)).append(" row=").append(row).append(" y=").append(point.y).append("\n");
          }
          Object folding=editorType.getMethod("getFoldingModel").invoke(editor);
          Object regions=Class.forName("com.intellij.openapi.editor.FoldingModel").getMethod("getAllFoldRegions").invoke(folding);
          Class<?> foldType=Class.forName("com.intellij.openapi.editor.FoldRegion");
          for(int fold=0;fold<java.lang.reflect.Array.getLength(regions);fold++) {
            Object region=java.lang.reflect.Array.get(regions,fold);
            result.append("REF_FOLD writable=").append(documentType.getMethod("isWritable").invoke(document)).append(" start=").append(foldType.getMethod("getStartOffset").invoke(region)).append(" end=").append(foldType.getMethod("getEndOffset").invoke(region)).append(" expanded=").append(foldType.getMethod("isExpanded").invoke(region)).append("\n");
          }
          if(!(boolean)documentType.getMethod("isWritable").invoke(document)) {
            Class<?> managerType=Class.forName("com.intellij.ide.DataManager");
            Object manager=managerType.getMethod("getInstance").invoke(null);
            Object context=managerType.getMethod("getDataContext",Component.class).invoke(manager,content);
            Object key=Class.forName("com.intellij.diff.tools.util.DiffDataKeys").getField("DIFF_VIEWER").get(null);
            Object viewer=Class.forName("com.intellij.openapi.actionSystem.DataKey").getMethod("getData",Class.forName("com.intellij.openapi.actionSystem.DataContext")).invoke(key,context);
            Object settings=viewer.getClass().getMethod("getTextSettings").invoke(viewer);
            result.append("REF_MODE aligned=").append(settings.getClass().getMethod("isEnableAligningChangesMode").invoke(settings)).append(" sync=").append(settings.getClass().getMethod("isEnableSyncScroll").invoke(settings)).append(" expanded=").append(settings.getClass().getMethod("isExpandByDefault").invoke(settings)).append("\n");
          }
        }
        if (!(boolean)documentType.getMethod("isWritable").invoke(document)) {
          Class<?> diffType = Class.forName("com.intellij.diff.util.TextDiffType");
          for (String name : new String[]{"INSERTED", "DELETED", "MODIFIED"}) {
            Object type = diffType.getField(name).get(null);
            Color color = (Color)diffType.getMethod("getColor", editorType).invoke(type, editor);
            Color ignored = (Color)diffType.getMethod("getIgnoredColor", editorType).invoke(type, editor);
            result.append("DIFF_COLOR ").append(name).append(" color=").append(Integer.toHexString(color.getRGB())).append(" ignored=").append(Integer.toHexString(ignored.getRGB())).append("\n");
          }
        }
      }
    } catch (ReflectiveOperationException error) { result.append("EDITOR_ERROR ").append(error).append("\n"); }
    return result.toString();
  }

  private static void describe(Component component, StringBuilder result) {
    if (!component.isShowing()) return;
    if (component instanceof javax.swing.JTable) result.append("TABLE ").append(component.getClass().getName()).append(" rows=").append(((javax.swing.JTable)component).getRowCount()).append("\n");
    if (component instanceof JList) {
      JList list = (JList)component;
      result.append("LIST ").append(component.getClass().getName()).append(" bounds=").append(component.getBounds()).append(" selected=").append(list.getSelectedIndex()).append("\n");
      for (int i=0; i<list.getModel().getSize(); i++) {
        Object item = list.getModel().getElementAt(i);
        String value = String.valueOf(item);
        try { value = String.valueOf(item.getClass().getMethod("getText").invoke(item)); } catch (ReflectiveOperationException ignored) {}
        result.append("LISTITEM ").append(i).append(" ").append(value).append("\n");
        Component renderer = list.getCellRenderer().getListCellRendererComponent(list, item, i, i == list.getSelectedIndex(), false);
        labels(renderer, result);
      }
    }
    if (component instanceof JTree) {
      JTree tree = (JTree)component;
      result.append("TREE ").append(component.getClass().getName()).append(" rows=").append(tree.getRowCount()).append("\n");
      for (int row = 0; row < Math.min(16, tree.getRowCount()); row++) {
        TreePath path = tree.getPathForRow(row);
        result.append("ROW ").append(row).append(" ").append(path == null ? "" : path.getLastPathComponent()).append("\n");
      }
    }
    if (component instanceof JMenuItem) {
      JMenuItem item = (JMenuItem)component;
      result.append("ITEM ").append(item.getText()).append(" enabled=").append(item.isEnabled())
        .append(" shortcut=").append(item.getAccelerator()).append(" bounds=").append(item.getBounds()).append("\n");
    } else if (component instanceof JButton || component instanceof JCheckBox) {
      AbstractButton button = (AbstractButton)component;
      result.append("BUTTON ").append(button.getText()).append(" selected=").append(button.isSelected())
        .append(" enabled=").append(button.isEnabled()).append(" bounds=").append(button.getBounds())
        .append(" screen=").append(button.getLocationOnScreen()).append(" focused=").append(button.isFocusOwner()).append("\n");
    } else if (component instanceof JSeparator) {
      result.append("SEPARATOR\n");
    }
    if (component instanceof Container) for (Component child : ((Container)component).getComponents()) describe(child, result);
  }

  private static void labels(Component component, StringBuilder result) {
    if (component instanceof JLabel) {
      String text = ((JLabel)component).getText();
      if (text != null && !text.isEmpty()) result.append("LABEL ").append(text.replace("\n", "\\n")).append(" color=").append(String.format("%06x", component.getForeground().getRGB() & 0xffffff)).append(" font=").append(component.getFont()).append("\n");
    }
    if (component instanceof Container) for (Component child : ((Container)component).getComponents()) labels(child, result);
  }
}
