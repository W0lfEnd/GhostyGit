"""Generate fixtures with the original Rebased Bek classes and a Java test adapter."""
import json
import random
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REFERENCE = ROOT / ".references/rebased"
REVISION = "9f02ffbcfe22f35741991d51f9789eddd9a007ff"
WORK = ROOT / "artifacts/bek-oracle"
PACKAGE = "com.intellij.vcs.log.graph.impl.facade.sort.bek"
SOURCE = "platform/vcs-log/graph/src/com/intellij/vcs/log/graph/impl/facade/sort/bek/"


def write(name, content):
    path = WORK / (name.replace(".", "/") + ".java")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")


def main():
    for name in ["BekBranch", "BekBranchCreator", "BekBranchMerger", "BekEdgeRestrictions"]:
        blob = subprocess.check_output(["git", "-C", str(REFERENCE), "show", f"{REVISION}:{SOURCE}{name}.java"])
        write(f"{PACKAGE}.{name}", blob.decode())

    # These adapters supply collection and graph APIs. The Bek classes stay unchanged.
    stubs = {
        "org.jetbrains.annotations.NotNull": "import java.lang.annotation.*; @Target({ElementType.TYPE_USE,ElementType.PARAMETER,ElementType.METHOD,ElementType.FIELD}) public @interface NotNull {}",
        "org.jetbrains.annotations.Nullable": "import java.lang.annotation.*; @Target({ElementType.TYPE_USE,ElementType.PARAMETER,ElementType.METHOD,ElementType.FIELD}) public @interface Nullable {}",
        "com.intellij.openapi.diagnostic.Logger": "public class Logger {public static Logger getInstance(Class<?> c){return new Logger();} public void assertTrue(boolean b){if(!b)throw new AssertionError();}}",
        "com.intellij.openapi.util.Pair": "public class Pair<A,B>{public final A first;public final B second;private Pair(A a,B b){first=a;second=b;}public static <A,B> Pair<A,B> create(A a,B b){return new Pair<>(a,b);}}",
        "com.intellij.util.containers.ContainerUtil": "import java.util.*;public class ContainerUtil{public static <T> List<T> reverse(List<T> list){List<T> copy=new ArrayList<>(list);Collections.reverse(copy);return copy;}}",
        "com.intellij.vcs.log.graph.api.LinearGraph": "import java.util.*;public interface LinearGraph{int nodesCount(); List<Integer> down(int n); List<Integer> up(int n);}",
        "com.intellij.vcs.log.graph.utils.LinearGraphUtils": "import java.util.*;import com.intellij.vcs.log.graph.api.LinearGraph;public class LinearGraphUtils{public static List<Integer> getDownNodes(LinearGraph g,int n){return g.down(n);}public static List<Integer> getUpNodes(LinearGraph g,int n){return g.up(n);}}",
        "com.intellij.vcs.log.graph.utils.TimestampGetter": "public interface TimestampGetter{long getTimestamp(int n);}",
        "com.intellij.vcs.log.graph.utils.Flags": "public interface Flags{boolean get(int n);void set(int n,boolean b);}",
        "com.intellij.vcs.log.graph.utils.impl.BitSetFlags": "import com.intellij.vcs.log.graph.utils.Flags;public class BitSetFlags implements Flags{private final boolean[] b;public BitSetFlags(int n,boolean v){b=new boolean[n];java.util.Arrays.fill(b,v);}public boolean get(int n){return b[n];}public void set(int n,boolean v){b[n]=v;}}",
        "com.intellij.vcs.log.graph.utils.Dfs": "public class Dfs{public static class NextNode{public static final int NODE_NOT_FOUND=-1;}}",
        "com.intellij.vcs.log.graph.utils.DfsUtilKt": "import java.util.*;import java.util.function.IntUnaryOperator;public class DfsUtilKt{public static void walk(int start,IntUnaryOperator f){ArrayDeque<Integer> s=new ArrayDeque<>();s.push(start);while(!s.isEmpty()){int next=f.applyAsInt(s.peek());if(next==-1)s.pop();else s.push(next);}}}",
        "com.intellij.vcs.log.graph.utils.IntIntMultiMap": "import java.util.*;public class IntIntMultiMap{private final Map<Integer,Set<Integer>> m=new HashMap<>();public void putValue(int k,int v){m.computeIfAbsent(k,x->new LinkedHashSet<>()).add(v);}public Collection<Integer> get(int k){return m.getOrDefault(k,Set.of());}public void remove(int k,int v){Set<Integer>s=m.get(k);if(s!=null){s.remove(v);if(s.isEmpty())m.remove(k);}}public boolean containsKey(int k){return m.containsKey(k);}}",
        "com.intellij.vcs.log.graph.impl.permanent.GraphLayoutImpl": "import java.util.*;public class GraphLayoutImpl{private final int[] layout;private final List<Integer> heads;public GraphLayoutImpl(int[] l,List<Integer> h){layout=l;heads=h;}public int getLayoutIndex(int n){return layout[n];}public List<Integer> getHeadNodeIndex(){return heads;}}",
    }
    for name, body in stubs.items():
        write(name, f"package {name.rsplit('.', 1)[0]};\n{body}\n")

    write(f"{PACKAGE}.Oracle", """package com.intellij.vcs.log.graph.impl.facade.sort.bek;
import java.util.*;
import com.intellij.vcs.log.graph.api.LinearGraph;
import com.intellij.vcs.log.graph.impl.permanent.GraphLayoutImpl;
import com.intellij.vcs.log.graph.utils.DfsUtilKt;
public class Oracle {
  static class Graph implements LinearGraph {
    List<List<Integer>> parents=new ArrayList<>(),children=new ArrayList<>();
    public int nodesCount(){return parents.size();}
    public List<Integer> down(int n){return parents.get(n);}
    public List<Integer> up(int n){return children.get(n);}
  }
  // Direct translation of GraphLayoutBuilder.build(graph, sortedHeads).
  static GraphLayoutImpl layout(Graph g,List<Integer> heads) {
    int[] values=new int[g.nodesCount()],current={1};List<Integer> important=new ArrayList<>();
    for(int head:heads) {
      if(values[head]!=0)continue;
      important.add(head);
      DfsUtilKt.walk(head,node->{
        boolean first=values[node]==0;
        if(first)values[node]=current[0];
        for(int down:g.down(node))if(values[down]==0)return down;
        if(first)current[0]++;
        return -1;
      });
    }
    return new GraphLayoutImpl(values,important);
  }
  public static void main(String[] args) {
    Scanner input=new Scanner(System.in);int cases=input.nextInt();
    for(int c=0;c<cases;c++) {
      int n=input.nextInt(),hc=input.nextInt();Graph g=new Graph();long[] time=new long[n];
      List<Integer> heads=new ArrayList<>();for(int h=0;h<hc;h++)heads.add(input.nextInt());
      for(int i=0;i<n;i++) {
        time[i]=input.nextLong()*1000;int pc=input.nextInt();List<Integer> p=new ArrayList<>();
        for(int j=0;j<pc;j++)p.add(input.nextInt());g.parents.add(p);g.children.add(new ArrayList<>());
      }
      for(int i=0;i<n;i++)for(int p:g.down(i))g.children.get(p).add(i);
      var branches=new BekBranchCreator(g,layout(g,heads)).getResult();
      var result=new BekBranchMerger(branches.first,branches.second,i->time[i]).getResult();
      System.out.println(result.toString());
    }
  }
}
""")
    rng = random.Random(0xBECCA5E)
    cases = []
    for case in range(320):
        count = 2 + case % 199
        rows = []
        stamps = []
        for node in range(count):
            choices = list(range(node + 1, count))
            degree = min(len(choices), rng.choices([0, 1, 2, 3, 8], [1, 12, 5, 2, 1])[0])
            rows.append(rng.sample(choices, degree))
            stamps.append(rng.choice([0, 1, 14400, 14401, 259200, 259201]) * rng.randrange(-5, 6))
        children = {p for row in rows for p in row}
        heads = [n for n in range(count) if n not in children or rng.randrange(8) == 0]
        rng.shuffle(heads)
        cases.append(dict(parents=rows, timestamps=stamps, heads=heads))
    # Long blocks exercise both sides of the 20-commit and time boundaries.
    for seconds in [14400, 14401, 259200, 259201]:
        count = 100
        rows = [[i + 2] if i < count - 2 else [] for i in range(count)]
        rows[-2] = [count - 1]
        cases.append(dict(parents=rows, timestamps=[(count-i)*seconds for i in range(count)], heads=[0, 1]))
    data = [str(len(cases))]
    for case in cases:
        data.append(f"{len(case['parents'])} {len(case['heads'])} " + " ".join(map(str, case["heads"])))
        for stamp, parents in zip(case["timestamps"], case["parents"]):
            data.append(f"{stamp} {len(parents)} " + " ".join(map(str, parents)))
    java = ROOT / ".references/runtime/rebased-1.1.24/jbr/bin"
    sources = sorted(str(p) for p in WORK.rglob("*.java"))
    subprocess.run([str(java / "javac.exe"), "-d", str(WORK / "classes"), *sources], check=True)
    output = subprocess.check_output([str(java / "java.exe"), "-cp", str(WORK / "classes"), f"{PACKAGE}.Oracle"], input="\n".join(data).encode())
    orders = output.decode().splitlines()
    assert len(orders) == len(cases)
    for case, order in zip(cases, orders):
        case["expected"] = json.loads(order)
    fixture = ROOT / "tests/data/bek-reference.json"
    fixture.parent.mkdir(parents=True, exist_ok=True)
    fixture.write_text(json.dumps(dict(revision=REVISION, cases=cases), separators=(",", ":")) + "\n", encoding="utf-8")
    print(f"Generated {len(cases)} cases with the original Rebased Bek classes: {fixture}")


if __name__ == "__main__":
    main()
